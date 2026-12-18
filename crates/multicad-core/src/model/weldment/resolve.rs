//! Member resolution: the profile section in its own coordinates, the member
//! frame in world millimeters, and the placed section. Section coordinates
//! put the bounding box at [0, width] × [0, height]; an angle's heel is the
//! origin with legs along +x and +y.
use super::*;
use crate::{
    materials::ProfileShape, model::common::number, parameters::EvaluatedParameters,
    references::ReferenceFrame,
};
use multicad_precision::PortableMath as _;

pub(crate) const PATH_TOLERANCE_MM: f64 = 1e-3;

pub(crate) mod vec3 {
    pub fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
    }
    pub fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }
    pub fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
        [a[0] * s, a[1] * s, a[2] * s]
    }
    pub fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }
    pub fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }
    pub fn norm(a: [f64; 3]) -> f64 {
        dot(a, a).sqrt()
    }
    pub fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
        let n = norm(a);
        (n > 1e-12).then(|| scale(a, 1. / n))
    }
    pub fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
        norm(sub(a, b))
    }
}
use vec3::*;

/// One exact segment of a section boundary, in section millimeters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SectionEdge {
    Line {
        a: [f64; 2],
        b: [f64; 2],
    },
    Arc {
        center: [f64; 2],
        a: [f64; 2],
        b: [f64; 2],
        /// Traversal direction from `a` to `b`; closed-form sections use
        /// counterclockwise arcs only.
        clockwise: bool,
    },
}

/// One closed section boundary in section coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum SectionLoop {
    /// Counterclockwise vertices.
    Polygon(Vec<[f64; 2]>),
    /// Exact lines and counterclockwise circular arcs.
    Curved(Vec<SectionEdge>),
    Circle {
        center: [f64; 2],
        radius_mm: f64,
    },
}
/// A stable side of the profile cross-section, independent of member rotation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileGrooveSide {
    MinX,
    MaxX,
    MinY,
    MaxY,
}
impl ProfileGrooveSide {
    pub const ALL: [Self; 4] = [Self::MinX, Self::MaxX, Self::MinY, Self::MaxY];

    pub fn token(self) -> &'static str {
        match self {
            Self::MinX => "min_x",
            Self::MaxX => "max_x",
            Self::MinY => "min_y",
            Self::MaxY => "max_y",
        }
    }

    /// Identify a current native face by its semantic extrusion provenance.
    pub fn from_member_role(role: &str) -> Option<Self> {
        let (side, _) = role.strip_prefix("member.groove.")?.split_once('.')?;
        Self::ALL.into_iter().find(|s| s.token() == side)
    }
}

pub const ITEM_LINE_8_WIDTH_MM: f64 = 40.;
pub const ITEM_LINE_8_CORE_DIAMETER_MM: f64 = 6.8;
pub const ITEM_LINE_8_GROOVE_MOUTH_MM: f64 = 8.;
pub const ITEM_LINE_8_GROOVE_LIP_DEPTH_MM: f64 = 4.5;
pub const ITEM_LINE_8_GROOVE_DEPTH_MM: f64 = 12.25;

const ITEM_LINE_8_CORNER_RADIUS_MM: f64 = 4.;
// The item 0.0.026.03 sheet (status 18.07.25) dimensions the outer
// section, core, mouth and depths. These independent taper targets
// approximate the undimensioned groove flanks and omit internal fillets.
// (Half-width from groove center, depth from the outer face.)
const ITEM_LINE_8_GROOVE_FLANK: [[f64; 2]; 4] = [
    [9.25, ITEM_LINE_8_GROOVE_LIP_DEPTH_MM],
    [7.75, 8.],
    [5.75, 10.],
    [2.75, ITEM_LINE_8_GROOVE_DEPTH_MM],
];
const ITEM_LINE_8_EDGES_PER_SIDE: usize = 6 + 2 * ITEM_LINE_8_GROOVE_FLANK.len();
const ITEM_LINE_8_SIDES: [ProfileGrooveSide; 4] = [
    ProfileGrooveSide::MinY,
    ProfileGrooveSide::MaxX,
    ProfileGrooveSide::MaxY,
    ProfileGrooveSide::MinX,
];

fn item_line_8_outer() -> Vec<SectionEdge> {
    let w = ITEM_LINE_8_WIDTH_MM;
    let c = w / 2.;
    let r = ITEM_LINE_8_CORNER_RADIUS_MM;
    let m = ITEM_LINE_8_GROOVE_MOUTH_MM / 2.;
    let lip = ITEM_LINE_8_GROOVE_LIP_DEPTH_MM;
    let mut side = vec![[r, 0.], [c - m, 0.], [c - m, lip]];
    side.extend(ITEM_LINE_8_GROOVE_FLANK.map(|[half, depth]| [c - half, depth]));
    side.extend(
        ITEM_LINE_8_GROOVE_FLANK
            .iter()
            .rev()
            .map(|&[half, depth]| [c + half, depth]),
    );
    side.extend([[c + m, lip], [c + m, 0.], [w - r, 0.]]);
    let rotate = |[x, y]: [f64; 2]| [w - y, x];
    let mut center = [w - r, r];
    let mut edges = Vec::with_capacity(4 * ITEM_LINE_8_EDGES_PER_SIDE);
    for _ in ITEM_LINE_8_SIDES {
        edges.extend(
            side.windows(2)
                .map(|p| SectionEdge::Line { a: p[0], b: p[1] }),
        );
        edges.push(SectionEdge::Arc {
            center,
            a: side[side.len() - 1],
            b: rotate(side[0]),
            clockwise: false,
        });
        for point in &mut side {
            *point = rotate(*point);
        }
        center = rotate(center);
    }
    edges
}

/// A counterclockwise rectangle from `min` to `max` with circular corners of
/// `radius`. A full-round side (radius = half that side) leaves out its
/// zero-length straight edge; a full round square is a circle.
fn rounded_rect(min: [f64; 2], max: [f64; 2], radius: f64) -> SectionLoop {
    let ([x0, y0], [x1, y1], r) = (min, max, radius);
    if r <= 0. {
        return SectionLoop::Polygon(vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
    }
    let (w, h) = (x1 - x0, y1 - y0);
    if (w - 2. * r).abs() <= 1e-12 && (h - 2. * r).abs() <= 1e-12 {
        return SectionLoop::Circle {
            center: [x0 + r, y0 + r],
            radius_mm: r,
        };
    }
    let mut edges = vec![];
    let line = |a: [f64; 2], b: [f64; 2], edges: &mut Vec<SectionEdge>| {
        if (b[0] - a[0]).abs() + (b[1] - a[1]).abs() > 1e-12 {
            edges.push(SectionEdge::Line { a, b });
        }
    };
    let arc = |center: [f64; 2], a: [f64; 2], b: [f64; 2]| SectionEdge::Arc {
        center,
        a,
        b,
        clockwise: false,
    };
    line([x0 + r, y0], [x1 - r, y0], &mut edges);
    edges.push(arc([x1 - r, y0 + r], [x1 - r, y0], [x1, y0 + r]));
    line([x1, y0 + r], [x1, y1 - r], &mut edges);
    edges.push(arc([x1 - r, y1 - r], [x1, y1 - r], [x1 - r, y1]));
    line([x1 - r, y1], [x0 + r, y1], &mut edges);
    edges.push(arc([x0 + r, y1 - r], [x0 + r, y1], [x0, y1 - r]));
    line([x0, y1 - r], [x0, y0 + r], &mut edges);
    edges.push(arc([x0 + r, y0 + r], [x0, y0 + r], [x0 + r, y0]));
    SectionLoop::Curved(edges)
}

/// A counterclockwise polygon whose vertex `i` is rounded by a circular
/// fillet of `radii[i]` (0 keeps it sharp): a convex corner gets a
/// counterclockwise arc, a concave one a clockwise arc, each tangent to both
/// neighbouring edges. Callers keep the fillets within their edges.
pub(crate) fn filleted_polygon(points: &[[f64; 2]], radii: &[f64]) -> SectionLoop {
    let n = points.len();
    let unit = |v: [f64; 2]| {
        let l = v[0].portable_hypot(v[1]);
        [v[0] / l, v[1] / l]
    };
    // Each corner: where it starts and ends, and its arc if rounded.
    let corners: Vec<_> = (0..n)
        .map(|i| {
            let (a, p, b) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
            let r = radii[i];
            if r <= 0. {
                return (p, p, None);
            }
            let d1 = unit([a[0] - p[0], a[1] - p[1]]);
            let d2 = unit([b[0] - p[0], b[1] - p[1]]);
            let cos = d1[0] * d2[0] + d1[1] * d2[1];
            // Tangent distance r / tan(φ/2) and centre distance r / sin(φ/2).
            let tangent = r * ((1. + cos) / (1. - cos)).sqrt();
            let centre = r / ((1. - cos) / 2.).sqrt();
            let bisector = unit([d1[0] + d2[0], d1[1] + d2[1]]);
            let t1 = [p[0] + d1[0] * tangent, p[1] + d1[1] * tangent];
            let t2 = [p[0] + d2[0] * tangent, p[1] + d2[1] * tangent];
            let center = [p[0] + bisector[0] * centre, p[1] + bisector[1] * centre];
            let turn = (p[0] - a[0]) * (b[1] - p[1]) - (p[1] - a[1]) * (b[0] - p[0]);
            (t1, t2, Some((center, turn < 0.)))
        })
        .collect();
    let mut edges = vec![];
    for i in 0..n {
        let (start, end, arc) = corners[i];
        if let Some((center, clockwise)) = arc {
            edges.push(SectionEdge::Arc {
                center,
                a: start,
                b: end,
                clockwise,
            });
        }
        let next = corners[(i + 1) % n].0;
        if (next[0] - end[0]).abs() + (next[1] - end[1]).abs() > 1e-12 {
            edges.push(SectionEdge::Line { a: end, b: next });
        }
    }
    SectionLoop::Curved(edges)
}

fn item_line_8_area() -> f64 {
    let r = ITEM_LINE_8_CORNER_RADIUS_MM;
    let core = ITEM_LINE_8_CORE_DIAMETER_MM / 2.;
    let groove = ITEM_LINE_8_GROOVE_MOUTH_MM * ITEM_LINE_8_GROOVE_LIP_DEPTH_MM
        + ITEM_LINE_8_GROOVE_FLANK
            .windows(2)
            .map(|p| {
                let [a, b] = [p[0], p[1]];
                (a[0] + b[0]) * (b[1] - a[1])
            })
            .sum::<f64>();
    ITEM_LINE_8_WIDTH_MM.powi(2)
        - (4. - std::f64::consts::PI) * r * r
        - std::f64::consts::PI * core * core
        - 4. * groove
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileSection {
    pub designation: String,
    pub shape: ProfileShape,
    pub width_mm: f64,
    pub height_mm: f64,
    /// Tube wall, or angle leg thickness; none for a solid bar.
    pub wall_mm: Option<f64>,
    /// Bar length the stock is supplied in.
    pub stock_length_mm: f64,
    /// The resolved sketch section of `ProfileShape::Sketch` stock.
    pub custom: Option<super::SketchSection>,
    /// Outside corner radius of a rectangular section; none when sharp.
    pub corner_radius_mm: Option<f64>,
    /// Web thickness of a channel, T or I/H section (`wall_mm` is then the
    /// flange thickness); none for every other shape.
    pub web_mm: Option<f64>,
    /// The standard table row of a channel or I/H section picked as a
    /// standard size (CAD-445): its root radii, toe radii and flange taper
    /// shape the exact section. None for a parametric, sharp section.
    pub standard: Option<&'static crate::materials::TableSize>,
}
impl ProfileSection {
    pub fn from_stock(stock: &Stock) -> Result<Self, DocumentError> {
        let StockKind::Profile {
            designation,
            length_mm,
            width_mm,
            height_mm,
            wall_mm,
            shape,
            section,
            corner_radius_mm,
            web_mm,
            standard_size,
            saw_kerf_mm: _,
        } = &stock.specification
        else {
            return Err(invalid("Members need profile stock"));
        };
        let custom = match (shape, section) {
            (ProfileShape::Sketch, Some(section)) => {
                Some(super::resolve_sketch_section(&section.sketch)?)
            }
            (ProfileShape::Sketch, None) => {
                return Err(invalid("Sketch-based profile stock has no section sketch"));
            }
            _ => None,
        };
        Ok(Self {
            designation: designation.clone(),
            shape: *shape,
            width_mm: *width_mm,
            height_mm: *height_mm,
            wall_mm: *wall_mm,
            stock_length_mm: *length_mm,
            custom,
            corner_radius_mm: corner_radius_mm.filter(|_| *shape == ProfileShape::Rectangular),
            web_mm: web_mm.filter(|_| shape.has_web()),
            standard: standard_size
                .as_ref()
                .and_then(|size| crate::materials::table_size(&size.designation))
                .filter(|row| row.series.shape() == *shape),
        })
    }
    pub fn is_sketch(&self) -> bool {
        self.custom.is_some()
    }
    /// Exact extent of the section in a section-plane direction: the largest
    /// `dot(p, direction)` over the outside boundary.
    pub fn support(&self, direction: [f64; 2]) -> f64 {
        match &self.custom {
            Some(custom) => super::sketch_section::support(&custom.outer, direction),
            None => super::sketch_section::support(&self.outer(0.), direction),
        }
    }
    pub fn is_item_line_8_40x40(&self) -> bool {
        self.shape == ProfileShape::ItemLine8_40x40
    }

    pub fn is_hollow(&self) -> bool {
        if let Some(custom) = &self.custom {
            return !custom.holes.is_empty();
        }
        self.is_item_line_8_40x40()
            || (self.wall_mm.is_some()
                && matches!(self.shape, ProfileShape::Rectangular | ProfileShape::Round))
    }
    /// A parametric channel, T or I/H section: straight-sided and open.
    pub fn is_open_section(&self) -> bool {
        self.shape.has_web()
    }
    /// Why a channel, T or I/H section cannot be grown by `grow_mm` without
    /// its flanges' inner faces meeting, if it cannot.
    pub fn grow_problem(&self, grow_mm: f64) -> Option<String> {
        let (h, tf) = (self.height_mm, self.wall_mm.unwrap_or(0.));
        let gap = match self.shape {
            ProfileShape::Channel | ProfileShape::Beam => h - 2. * tf,
            _ => return None,
        };
        (gap <= 2. * grow_mm).then(|| {
            format!(
                "A {grow_mm} mm clearance closes the {gap} mm opening between the flanges; use a smaller gap"
            )
        })
    }
    /// Whether the side of this section facing `direction` (a section
    /// axis, in section coordinates) is one flat face across the whole
    /// section: a beam's flanges, a channel's web back and flange faces, a
    /// T's flange top.
    pub fn full_flat_face(&self, direction: [f64; 2]) -> bool {
        let square = 1. - 1e-9;
        let (dx, dy) = (direction[0], direction[1]);
        match self.shape {
            ProfileShape::Beam => dy.abs() >= square,
            ProfileShape::Channel => dy.abs() >= square || dx <= -square,
            ProfileShape::Tee => dy >= square,
            _ => true,
        }
    }
    /// The grown outside of a straight-sided section swept away from
    /// `toward` (a section axis pointing from the section to a branch) to
    /// its far side: everything a branch coming from `toward` is fitted
    /// against (CAD-444). Counterclockwise section coordinates, or none
    /// when `toward` is not a section axis.
    pub fn shadow(&self, grow_mm: f64, toward: [f64; 2]) -> Option<Vec<[f64; 2]>> {
        let SectionLoop::Polygon(points) = self.outer(grow_mm) else {
            return None;
        };
        let square = 1. - 1e-9;
        let (k, sign) = if toward[0].abs() >= square {
            (0, toward[0].signum())
        } else if toward[1].abs() >= square {
            (1, toward[1].signum())
        } else {
            return None;
        };
        let j = 1 - k;
        let n = points.len();
        let mut breaks: Vec<f64> = points.iter().map(|p| p[j]).collect();
        breaks.sort_by(f64::total_cmp);
        breaks.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
        let far = points
            .iter()
            .map(|p| sign * p[k])
            .fold(f64::INFINITY, f64::min);
        // The highest crossing (toward the branch) over each interval.
        let mut steps: Vec<(f64, f64, f64)> = vec![];
        for w in breaks.windows(2) {
            let m = (w[0] + w[1]) / 2.;
            let top = (0..n)
                .filter_map(|i| {
                    let (a, b) = (points[i], points[(i + 1) % n]);
                    ((a[j] - m) * (b[j] - m) < 0.).then(|| {
                        let t = (m - a[j]) / (b[j] - a[j]);
                        sign * (a[k] + t * (b[k] - a[k]))
                    })
                })
                .fold(f64::NEG_INFINITY, f64::max);
            match steps.last_mut() {
                Some(last) if (last.2 - top).abs() < 1e-12 => last.1 = w[1],
                _ => steps.push((w[0], w[1], top)),
            }
        }
        let point = |t: f64, c: f64| {
            let mut q = [0.; 2];
            q[j] = t;
            q[k] = sign * c;
            q
        };
        let mut outline = vec![point(steps[0].0, far)];
        for (a, b, top) in &steps {
            outline.push(point(*a, *top));
            outline.push(point(*b, *top));
        }
        outline.push(point(steps.last()?.1, far));
        let area: f64 = (0..outline.len())
            .map(|i| {
                let (p, q) = (outline[i], outline[(i + 1) % outline.len()]);
                p[0] * q[1] - q[0] * p[1]
            })
            .sum();
        if area < 0. {
            outline.reverse();
        }
        Some(outline)
    }
    /// The straight-sided outline of a channel, T or I/H section,
    /// counterclockwise, with flanges of `wall_mm` and a web of `web_mm`.
    fn open_section_outline(&self) -> Vec<[f64; 2]> {
        let (w, h) = (self.width_mm, self.height_mm);
        let (tf, tw) = (self.wall_mm.unwrap_or(0.), self.web_mm.unwrap_or(0.));
        self.open_section_outline_of(w, h, tf, tw)
    }
    fn open_section_outline_of(&self, w: f64, h: f64, tf: f64, tw: f64) -> Vec<[f64; 2]> {
        let (a, b) = ((w - tw) / 2., (w + tw) / 2.);
        match self.shape {
            // Web on the −x side, flanges reaching toward +x.
            ProfileShape::Channel => vec![
                [0., 0.],
                [w, 0.],
                [w, tf],
                [tw, tf],
                [tw, h - tf],
                [w, h - tf],
                [w, h],
                [0., h],
            ],
            // Flange on top, centred web below it.
            ProfileShape::Tee => vec![
                [a, 0.],
                [b, 0.],
                [b, h - tf],
                [w, h - tf],
                [w, h],
                [0., h],
                [0., h - tf],
                [a, h - tf],
            ],
            _ => vec![
                [0., 0.],
                [w, 0.],
                [w, tf],
                [b, tf],
                [b, h - tf],
                [w, h - tf],
                [w, h],
                [0., h],
                [0., h - tf],
                [a, h - tf],
                [a, tf],
                [0., tf],
            ],
        }
    }
    /// The exact outline of a standard-size channel or I/H section: the
    /// sharp outline with its root radii, and for a tapered-flange channel
    /// the sloped inner flange faces and toe radii.
    fn standard_outline(&self, row: &crate::materials::TableSize) -> SectionLoop {
        let (w, h, tw, tf) = (row.width_mm, row.height_mm, row.web_mm, row.flange_mm);
        let (r, r2) = (row.root_radius_mm, row.toe_radius_mm.unwrap_or(0.));
        if self.shape == ProfileShape::Channel {
            // Inner flange face: thickness tf at `from_toe_mm` from the toe,
            // growing toward the web by `slope` per millimetre.
            let t = |x: f64| {
                row.taper()
                    .map_or(tf, |taper| tf + taper.slope * (w - taper.from_toe_mm - x))
            };
            return filleted_polygon(
                &[
                    [0., 0.],
                    [w, 0.],
                    [w, t(w)],
                    [tw, t(tw)],
                    [tw, h - t(tw)],
                    [w, h - t(w)],
                    [w, h],
                    [0., h],
                ],
                &[0., 0., r2, r, r, r2, 0., 0.],
            );
        }
        let radii = [0., 0., 0., r, r, 0., 0., 0., 0., r, r, 0.];
        filleted_polygon(&self.open_section_outline_of(w, h, tf, tw), &radii)
    }
    /// The outside boundary, grown outward by `grow_mm` (0 for the section
    /// itself; a positive value for a clearance envelope).
    pub fn outer(&self, grow_mm: f64) -> SectionLoop {
        let (w, h, g) = (self.width_mm, self.height_mm, grow_mm);
        if let Some(custom) = &self.custom {
            return if g == 0. {
                custom.outer.clone()
            } else {
                // A conservative outside cover. Copes against a custom
                // section are refused natively, so this never shapes a cut.
                SectionLoop::Polygon(vec![[-g, -g], [w + g, -g], [w + g, h + g], [-g, h + g]])
            };
        }
        match self.shape {
            ProfileShape::Rectangular => match self.corner_radius_mm {
                Some(r) => rounded_rect([-g, -g], [w + g, h + g], r + g),
                None => {
                    SectionLoop::Polygon(vec![[-g, -g], [w + g, -g], [w + g, h + g], [-g, h + g]])
                }
            },
            ProfileShape::Round => SectionLoop::Circle {
                center: [w / 2., h / 2.],
                radius_mm: w / 2. + g,
            },
            ProfileShape::Angle => {
                let t = self.wall_mm.unwrap_or(0.);
                SectionLoop::Polygon(vec![
                    [-g, -g],
                    [w + g, -g],
                    [w + g, t + g],
                    [t + g, t + g],
                    [t + g, h + g],
                    [-g, h + g],
                ])
            }
            ProfileShape::ItemLine8_40x40 if g == 0. => SectionLoop::Curved(item_line_8_outer()),
            ProfileShape::Channel | ProfileShape::Tee | ProfileShape::Beam if g == 0. => {
                match self.standard {
                    Some(row) => self.standard_outline(row),
                    None => SectionLoop::Polygon(self.open_section_outline()),
                }
            }
            // Every straight side moves out by the clearance; convex corners
            // stay square and concave ones move in, so the clearance to the
            // section is at least `g` everywhere (CAD-444).
            ProfileShape::Channel | ProfileShape::Tee | ProfileShape::Beam => {
                SectionLoop::Polygon(grow_rectilinear(&self.open_section_outline(), g))
            }
            // A conservative outside cover. The native evaluator refuses
            // weld/cope operations on the slotted mounting section.
            ProfileShape::ItemLine8_40x40 | ProfileShape::Sketch => {
                SectionLoop::Polygon(vec![[-g, -g], [w + g, -g], [w + g, h + g], [-g, h + g]])
            }
        }
    }

    /// Preserve semantic groove and lip identities instead of native face indices.
    pub fn slotted_outer_role(&self, edge: usize) -> Option<String> {
        if !self.is_item_line_8_40x40() {
            return None;
        }
        let side = ITEM_LINE_8_SIDES
            .get(edge / ITEM_LINE_8_EDGES_PER_SIDE)?
            .token();
        let segment = edge % ITEM_LINE_8_EDGES_PER_SIDE;
        let role = match segment {
            0 => "land_before".to_owned(),
            1 => "mouth_before".to_owned(),
            2 => "retention_before".to_owned(),
            6 => "floor".to_owned(),
            10 => "retention_after".to_owned(),
            11 => "mouth_after".to_owned(),
            12 => "land_after".to_owned(),
            13 => return Some(format!("corner_after.{side}")),
            _ => format!("flank.{segment}"),
        };
        Some(format!("groove.{side}.{role}"))
    }
    /// Inner boundaries of a hollow section.
    pub fn holes(&self) -> Vec<SectionLoop> {
        if let Some(custom) = &self.custom {
            return custom.holes.clone();
        }
        if self.is_item_line_8_40x40() {
            let center = [ITEM_LINE_8_WIDTH_MM / 2.; 2];
            return vec![SectionLoop::Circle {
                center,
                radius_mm: ITEM_LINE_8_CORE_DIAMETER_MM / 2.,
            }];
        }
        let Some(t) = self.wall_mm.filter(|_| self.is_hollow()) else {
            return vec![];
        };
        let (w, h) = (self.width_mm, self.height_mm);
        match self.shape {
            ProfileShape::Rectangular => {
                vec![
                    match crate::materials::inner_corner_radius(self.corner_radius_mm, Some(t)) {
                        Some(r) => rounded_rect([t, t], [w - t, h - t], r),
                        None => SectionLoop::Polygon(vec![
                            [t, t],
                            [w - t, t],
                            [w - t, h - t],
                            [t, h - t],
                        ]),
                    },
                ]
            }
            ProfileShape::Round => vec![SectionLoop::Circle {
                center: [w / 2., h / 2.],
                radius_mm: w / 2. - t,
            }],
            ProfileShape::Angle
            | ProfileShape::ItemLine8_40x40
            | ProfileShape::Sketch
            | ProfileShape::Channel
            | ProfileShape::Tee
            | ProfileShape::Beam => vec![],
        }
    }
    /// Exact cross-section area of the modeled section.
    pub fn area_mm2(&self) -> f64 {
        if let Some(custom) = &self.custom {
            return custom.area_mm2;
        }
        if let Some(row) = self.standard {
            // Exact: the filleted (and for UPN tapered) outline, integrated.
            return super::section_loop_moments(&self.standard_outline(row))[0];
        }
        let (w, h) = (self.width_mm, self.height_mm);
        // A rounded corner removes (4 − π)·r² from its rectangle.
        let corners = |r: Option<f64>| (4. - std::f64::consts::PI) * r.map_or(0., |r| r * r);
        let outer = w * h - corners(self.corner_radius_mm);
        match (self.shape, self.wall_mm) {
            (ProfileShape::Rectangular, None) => outer,
            (ProfileShape::Rectangular, Some(t)) => {
                outer
                    - ((w - 2. * t) * (h - 2. * t)
                        - corners(crate::materials::inner_corner_radius(
                            self.corner_radius_mm,
                            Some(t),
                        )))
            }
            (ProfileShape::Round, None) => std::f64::consts::PI * w * w / 4.,
            (ProfileShape::Round, Some(t)) => {
                let r = w / 2.;
                std::f64::consts::PI * (r * r - (r - t) * (r - t))
            }
            (ProfileShape::Angle, t) => {
                let t = t.unwrap_or(0.);
                w * t + (h - t) * t
            }
            (ProfileShape::ItemLine8_40x40, _) => item_line_8_area(),
            // A sketch section without its resolved geometry has no area.
            (ProfileShape::Sketch, _) => 0.,
            (ProfileShape::Channel | ProfileShape::Tee | ProfileShape::Beam, tf) => {
                let (tf, tw) = (tf.unwrap_or(0.), self.web_mm.unwrap_or(0.));
                match self.shape {
                    ProfileShape::Channel => w * h - (w - tw) * (h - 2. * tf),
                    ProfileShape::Tee => w * tf + tw * (h - tf),
                    _ => 2. * w * tf + tw * (h - 2. * tf),
                }
            }
        }
    }
    /// Points describing the outside shape: polygon vertices, or the four
    /// quadrant points and center of a circle. Used to compare placed
    /// sections, never as geometry.
    pub fn outline_points(&self) -> Vec<[f64; 2]> {
        if let Some(custom) = &self.custom {
            return super::sketch_section::sampled(&custom.outer);
        }
        if self.corner_radius_mm.is_some() || self.standard.is_some() {
            // Rounded corners are sampled at most 1° apart, so perimeters
            // and extents measured on these points include the arcs.
            return super::sketch_section::sampled(&self.outer(0.));
        }
        match self.outer(0.) {
            SectionLoop::Polygon(points) => points,
            SectionLoop::Curved(edges) => edges
                .into_iter()
                .map(|edge| match edge {
                    SectionEdge::Line { a, .. } | SectionEdge::Arc { a, .. } => a,
                })
                .collect(),
            SectionLoop::Circle { center, radius_mm } => vec![
                center,
                [center[0] + radius_mm, center[1]],
                [center[0], center[1] + radius_mm],
                [center[0] - radius_mm, center[1]],
                [center[0], center[1] - radius_mm],
            ],
        }
    }
    pub fn label(&self) -> String {
        let shape = match (self.shape, self.wall_mm) {
            (ProfileShape::Rectangular, Some(_)) if self.corner_radius_mm.is_some() => {
                "rectangular tube, rounded corners"
            }
            (ProfileShape::Rectangular, Some(_)) => "rectangular tube",
            (ProfileShape::Rectangular, None) if self.corner_radius_mm.is_some() => {
                "bar, rounded corners"
            }
            (ProfileShape::Rectangular, None) => "bar",
            (ProfileShape::Round, Some(_)) => "round tube",
            (ProfileShape::Round, None) => "round bar",
            (ProfileShape::Angle, _) => "angle",
            (ProfileShape::Channel, _) => "channel",
            (ProfileShape::Tee, _) => "T section",
            (ProfileShape::Beam, _) => "I/H beam",
            (ProfileShape::ItemLine8_40x40, _) => "item Line 8 40×40 · four open grooves",
            (ProfileShape::Sketch, _) if self.is_hollow() => "custom hollow sketch section",
            (ProfileShape::Sketch, _) => "custom sketch section",
        };
        format!("{} ({shape})", self.designation)
    }
}

/// A resolved straight path segment in world millimeters, with the
/// reference direction for the section height when the path supplies one
/// (a sketch normal).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathSegment {
    pub start: [f64; 3],
    pub end: [f64; 3],
    pub reference: Option<[f64; 3]>,
}
/// Member frame: `axis` runs along the path, `y` is the rotated section
/// height direction and `x = y × axis` the rotated width direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MemberFrame {
    pub axis: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
}
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedMember {
    pub stock: EntityId,
    pub stock_spec: Stock,
    pub section: ProfileSection,
    pub path: PathSegment,
    pub path_length_mm: f64,
    pub frame: MemberFrame,
    /// Section coordinates of the point that lies on the path.
    pub anchor_mm: [f64; 2],
    pub rotation_rad: f64,
    /// Extension beyond the path start and end; negative trims.
    pub extend_mm: [f64; 2],
}
impl ResolvedMember {
    /// Carry the authored section orientation with the path. Reconstructing it
    /// from the new axis alone would lose roll around that axis.
    pub fn transformed(mut self, pose: crate::model::RigidPose) -> Self {
        self.path.start = pose.point(self.path.start);
        self.path.end = pose.point(self.path.end);
        self.path.reference = self.path.reference.map(|v| pose.vector(v));
        self.frame.axis = pose.vector(self.frame.axis);
        self.frame.x = pose.vector(self.frame.x);
        self.frame.y = pose.vector(self.frame.y);
        self
    }

    /// Nominal length: path length plus both extensions.
    pub fn length_mm(&self) -> f64 {
        self.path_length_mm + self.extend_mm[0] + self.extend_mm[1]
    }
    /// Distance along the axis from the path start to the member start.
    pub fn start_offset_mm(&self) -> f64 {
        -self.extend_mm[0]
    }
    /// World point of section coordinates `p` at axial distance `s` from the
    /// path start.
    pub fn point(&self, p: [f64; 2], s: f64) -> [f64; 3] {
        let f = &self.frame;
        add(
            add(self.path.start, scale(f.axis, s)),
            add(
                scale(f.x, p[0] - self.anchor_mm[0]),
                scale(f.y, p[1] - self.anchor_mm[1]),
            ),
        )
    }
    /// Section plane origin at axial distance `s`: the world position of
    /// section coordinate (0, 0). Section u and v are the frame x and y.
    pub fn section_origin(&self, s: f64) -> [f64; 3] {
        self.point([0., 0.], s)
    }

    /// Groove mouth frame at a distance from the current extended start.
    /// U runs along the member, V completes a right-handed frame, and N
    /// points outward. The host occurrence pose is applied separately.
    pub fn groove_frame(
        &self,
        side: ProfileGrooveSide,
        station_mm: f64,
    ) -> Result<ReferenceFrame, DocumentError> {
        if !self.section.is_item_line_8_40x40() {
            return Err(invalid("Choose a compatible item Line 8 slotted member"));
        }
        if !station_mm.is_finite() || !(0. ..=self.length_mm()).contains(&station_mm) {
            return Err(invalid(
                "The groove station falls outside the current member span",
            ));
        }
        let w = ITEM_LINE_8_WIDTH_MM;
        let h = w / 2.;
        let (point, normal) = match side {
            ProfileGrooveSide::MinX => ([0., h], scale(self.frame.x, -1.)),
            ProfileGrooveSide::MaxX => ([w, h], self.frame.x),
            ProfileGrooveSide::MinY => ([h, 0.], scale(self.frame.y, -1.)),
            ProfileGrooveSide::MaxY => ([h, w], self.frame.y),
        };
        Ok(ReferenceFrame {
            origin_mm: self.point(point, self.start_offset_mm() + station_mm),
            u: self.frame.axis,
            v: cross(normal, self.frame.axis),
        })
    }

    /// Actual modeled end plane at the central bore, with outward N.
    pub fn slotted_end_frame(&self, end: MemberEnd) -> Result<ReferenceFrame, DocumentError> {
        if !self.section.is_item_line_8_40x40() {
            return Err(invalid("Choose a compatible item Line 8 slotted member"));
        }
        let (station, sign) = match end {
            MemberEnd::Start => (self.start_offset_mm(), -1.),
            MemberEnd::End => (self.start_offset_mm() + self.length_mm(), 1.),
        };
        let h = ITEM_LINE_8_WIDTH_MM / 2.;
        Ok(ReferenceFrame {
            origin_mm: self.point([h, h], station),
            u: self.frame.x,
            v: scale(self.frame.y, sign),
        })
    }
    /// Axial coordinate of a world point, from the path start.
    pub fn axial(&self, p: [f64; 3]) -> f64 {
        dot(sub(p, self.path.start), self.frame.axis)
    }
    /// The placed outline points at axial distance `s`.
    pub fn outline_world(&self, s: f64) -> Vec<[f64; 3]> {
        self.section
            .outline_points()
            .into_iter()
            .map(|p| self.point(p, s))
            .collect()
    }
}

/// The section height reference before rotation. A sketch normal is used
/// when the path has one; otherwise world +Z, or +Y for a vertical member.
fn reference_up(axis: [f64; 3], reference: Option<[f64; 3]>) -> [f64; 3] {
    let project = |r: [f64; 3]| unit(sub(r, scale(axis, dot(r, axis))));
    if let Some(up) = reference.and_then(project) {
        return up;
    }
    let vertical = axis[0].portable_hypot(axis[1]) < 1e-9;
    project(if vertical { [0., 1., 0.] } else { [0., 0., 1.] }).unwrap_or([0., 1., 0.])
}
pub fn member_frame(axis: [f64; 3], reference: Option<[f64; 3]>, rotation_rad: f64) -> MemberFrame {
    let y0 = reference_up(axis, reference);
    let x0 = cross(y0, axis);
    // Whole quarter turns keep the section axes exact: a rounding residue
    // of cos(90°) would tilt them off the frame's own axes, which exact
    // proofs against the turned member then refuse.
    let quarters = rotation_rad / std::f64::consts::FRAC_PI_2;
    let whole = quarters.round();
    let (s, c) = if (quarters - whole).abs() <= 1e-12 {
        match whole.rem_euclid(4.) as u8 {
            0 => (0., 1.),
            1 => (1., 0.),
            2 => (0., -1.),
            _ => (-1., 0.),
        }
    } else {
        rotation_rad.portable_sin_cos()
    };
    MemberFrame {
        axis,
        x: add(scale(x0, c), scale(y0, s)),
        y: add(scale(x0, -s), scale(y0, c)),
    }
}

fn mm(d: &Dimension, p: &EvaluatedParameters) -> Result<f64, DocumentError> {
    number(d, Unit::Millimeter, p)
}
/// Resolve a point-pair path. Sketch-line paths are solved by the native
/// evaluator, which passes the segment to [`resolve_member`]; frame member
/// paths use [`frame_member_path`].
pub fn point_path(
    path: &MemberPath,
    parameters: &EvaluatedParameters,
) -> Result<Option<PathSegment>, DocumentError> {
    let MemberPath::Points { start, end } = path else {
        return Ok(None);
    };
    let point = |p: &[Dimension; 3]| -> Result<[f64; 3], DocumentError> {
        Ok([
            mm(&p[0], parameters)?,
            mm(&p[1], parameters)?,
            mm(&p[2], parameters)?,
        ])
    };
    Ok(Some(PathSegment {
        start: point(start)?,
        end: point(end)?,
        reference: None,
    }))
}

/// Resolve a member against its stock, parameters and solved path segment.
/// A slot-profile frame member's ends move to the faces it butts at its
/// nodes (CAD-442).
pub fn resolve_member(
    document: &Document,
    parameters: &EvaluatedParameters,
    member: &MemberDefinition,
    path: PathSegment,
) -> Result<ResolvedMember, DocumentError> {
    let mut resolved = resolve_member_plain(document, parameters, member, path)?;
    if let MemberPath::FrameMember { frame, member: m } = &member.path
        && resolved.section.is_item_line_8_40x40()
    {
        let moved =
            super::frame_slots::slot_extension(document, parameters, *frame, *m, &resolved)?;
        resolved.extend_mm = [
            resolved.extend_mm[0] + moved[0],
            resolved.extend_mm[1] + moved[1],
        ];
        if resolved.length_mm() < PATH_TOLERANCE_MM {
            return Err(invalid(
                "The members it butts at its nodes leave nothing of this member",
            ));
        }
        if resolved.length_mm() > resolved.section.stock_length_mm + PATH_TOLERANCE_MM {
            return Err(invalid(
                "The item Line 8 member exceeds the selected stock length",
            ));
        }
    }
    Ok(resolved)
}
/// [`resolve_member`] without the slot-profile end moves.
pub(super) fn resolve_member_plain(
    document: &Document,
    parameters: &EvaluatedParameters,
    member: &MemberDefinition,
    path: PathSegment,
) -> Result<ResolvedMember, DocumentError> {
    let stock_spec = read_profile_stock(document, member.stock)?;
    let section = ProfileSection::from_stock(&stock_spec)?;
    let path_length_mm = distance(path.start, path.end);
    if path_length_mm < PATH_TOLERANCE_MM {
        return Err(invalid(
            "The member path has zero length; its start and end coincide",
        ));
    }
    let axis = scale(sub(path.end, path.start), 1. / path_length_mm);
    let mut rotation_rad = member
        .rotation
        .as_ref()
        .map_or(Ok(0.), |r| number(r, Unit::Radian, parameters))?;
    if let MemberPath::FrameMember { frame, member: m } = &member.path {
        rotation_rad += super::frame_roll(document, parameters, *frame, *m)?;
    }
    let extend_mm = [
        member
            .extend_start
            .as_ref()
            .map_or(Ok(0.), |d| mm(d, parameters))?,
        member
            .extend_end
            .as_ref()
            .map_or(Ok(0.), |d| mm(d, parameters))?,
    ];
    let member_length = path_length_mm + extend_mm[0] + extend_mm[1];
    if member_length < PATH_TOLERANCE_MM {
        return Err(invalid("The end extensions trim away the whole member"));
    }
    if section.is_item_line_8_40x40() && member_length > section.stock_length_mm + PATH_TOLERANCE_MM
    {
        return Err(invalid(
            "The item Line 8 member exceeds the selected stock length",
        ));
    }
    let mut anchor_mm = [
        member.anchor[0].fraction() * section.width_mm,
        member.anchor[1].fraction() * section.height_mm,
    ];
    let frame = member_frame(axis, path.reference, rotation_rad);
    if let MemberPath::FrameMember {
        frame: frame_id,
        member: frame_member,
    } = &member.path
    {
        anchor_mm = super::frame_anchor(
            document,
            parameters,
            *frame_id,
            *frame_member,
            &frame,
            &section,
            anchor_mm,
        )?;
    }
    Ok(ResolvedMember {
        stock: member.stock,
        stock_spec,
        frame,
        section,
        path,
        path_length_mm,
        anchor_mm,
        rotation_rad,
        extend_mm,
    })
}

/// A counterclockwise rectilinear polygon with every side moved outward by
/// `g`: each vertex moves by `g` along both of its sides' outward normals.
fn grow_rectilinear(points: &[[f64; 2]], g: f64) -> Vec<[f64; 2]> {
    let n = points.len();
    let normal = |a: [f64; 2], b: [f64; 2]| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        // Rectilinear sides: one of dx, dy is zero.
        let l = dx.abs().max(dy.abs());
        [dy / l, -dx / l]
    };
    (0..n)
        .map(|i| {
            let (prev, here, next) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
            let (a, b) = (normal(prev, here), normal(here, next));
            [here[0] + g * (a[0] + b[0]), here[1] + g * (a[1] + b[1])]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }
    #[test]
    fn frames_follow_reference_and_rotation() {
        // Horizontal along +X: height up, width toward −Y... x = Z × X = +Y.
        let f = member_frame([1., 0., 0.], None, 0.);
        assert_eq!(f.y, [0., 0., 1.]);
        assert_eq!(f.x, [0., 1., 0.]);
        // Vertical: height along +Y, width along +X.
        let f = member_frame([0., 0., 1.], None, 0.);
        assert_eq!(f.y, [0., 1., 0.]);
        assert_eq!(f.x, [1., 0., 0.]);
        // A sketch normal overrides; a quarter turn swaps the axes.
        let f = member_frame(
            [1., 0., 0.],
            Some([0., -1., 0.]),
            std::f64::consts::FRAC_PI_2,
        );
        near(f.x[1], -1.);
        near(f.y[2], -1.);
    }
    #[test]
    fn quarter_turns_keep_the_section_axes_exact() {
        // CAD-450: exact proofs against a rolled member need its axes
        // without the rounding residue of cos(90°).
        for (degrees, x, y) in [
            (90., [0., 0., 1.], [0., -1., 0.]),
            (180., [0., -1., 0.], [0., 0., -1.]),
            (270., [0., 0., -1.], [0., 1., 0.]),
            (-90., [0., 0., -1.], [0., 1., 0.]),
            (360., [0., 1., 0.], [0., 0., 1.]),
        ] {
            let f = member_frame([1., 0., 0.], None, f64::to_radians(degrees));
            assert_eq!((f.x, f.y), (x, y), "{degrees}°");
        }
        // Other turns keep their trigonometry.
        let f = member_frame([1., 0., 0.], None, f64::to_radians(30.));
        near(f.x[1], 3f64.sqrt() / 2.);
        near(f.x[2], 0.5);
    }
    #[test]
    fn section_areas_match_their_outlines() {
        let s = |shape, w, h, wall| ProfileSection {
            designation: "x".into(),
            shape,
            width_mm: w,
            height_mm: h,
            wall_mm: wall,
            stock_length_mm: 6000.,
            custom: None,
            corner_radius_mm: None,
            web_mm: None,
            standard: None,
        };
        near(
            s(ProfileShape::Rectangular, 40., 20., Some(2.)).area_mm2(),
            800. - 36. * 16.,
        );
        near(
            s(ProfileShape::Angle, 40., 30., Some(4.)).area_mm2(),
            160. + 104.,
        );
        assert!(
            s(ProfileShape::Angle, 40., 30., Some(4.))
                .holes()
                .is_empty()
        );
        assert_eq!(s(ProfileShape::Round, 30., 30., Some(2.)).holes().len(), 1);
    }
}

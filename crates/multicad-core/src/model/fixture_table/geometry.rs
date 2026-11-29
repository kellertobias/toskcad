//! Table-plane geometry of a fixture setup: hole centers, fixture outlines
//! and the rigid map from world coordinates onto the table.
use super::*;
use crate::parameters::EvaluatedParameters;
use multicad_precision::PortableMath as _;

/// A fixture outline in table coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum Outline {
    Circle {
        center: [f64; 2],
        radius_mm: f64,
    },
    /// Counterclockwise corners.
    Polygon(Vec<[f64; 2]>),
}
impl Outline {
    /// Corners, or points around a circle every 10°.
    pub fn points(&self) -> Vec<[f64; 2]> {
        match self {
            Self::Polygon(p) => p.clone(),
            Self::Circle { center, radius_mm } => (0..36)
                .map(|i| {
                    let (s, c) = (f64::from(i) * 10f64.to_radians()).portable_sin_cos();
                    [center[0] + radius_mm * c, center[1] + radius_mm * s]
                })
                .collect(),
        }
    }
    pub fn center(&self) -> [f64; 2] {
        match self {
            Self::Circle { center, .. } => *center,
            Self::Polygon(p) => {
                let n = p.len() as f64;
                [
                    p.iter().map(|q| q[0]).sum::<f64>() / n,
                    p.iter().map(|q| q[1]).sum::<f64>() / n,
                ]
            }
        }
    }
}

/// The center of hole (i, j) in table coordinates.
pub fn hole_center(grid: &TableGrid, hole: [u32; 2]) -> [f64; 2] {
    std::array::from_fn(|i| grid.first_hole_mm[i] + f64::from(hole[i]) * grid.pitch_mm[i])
}
fn rectangle(center: [f64; 2], half: [f64; 2], angle_rad: f64) -> Outline {
    let (s, c) = angle_rad.portable_sin_cos();
    let corner = |a: f64, b: f64| {
        [
            center[0] + a * half[0] * c - b * half[1] * s,
            center[1] + a * half[0] * s + b * half[1] * c,
        ]
    };
    Outline::Polygon(vec![
        corner(-1., -1.),
        corner(1., -1.),
        corner(1., 1.),
        corner(-1., 1.),
    ])
}
/// A placed fixture's outline on the table.
pub fn fixture_outline(
    table: &FixtureTable,
    kind: &FixtureType,
    position: &FixturePosition,
) -> Result<Outline, String> {
    let holes = occupied_holes(table, kind, position)?;
    let g = &table.grid;
    Ok(match (&kind.kind, position) {
        (FixtureKind::RoundPeg { outer_diameter_mm }, _) => Outline::Circle {
            center: hole_center(g, holes[0]),
            radius_mm: outer_diameter_mm / 2.,
        },
        (
            FixtureKind::RectangularPeg { size_mm, .. },
            FixturePosition::Hole { quarter_turn, .. },
        ) => {
            let (a, b) = (holes[0], holes[holes.len() - 1]);
            let (ca, cb) = (hole_center(g, a), hole_center(g, b));
            let size = if *quarter_turn {
                [size_mm[1], size_mm[0]]
            } else {
                *size_mm
            };
            rectangle(
                [(ca[0] + cb[0]) / 2., (ca[1] + cb[1]) / 2.],
                [size[0] / 2., size[1] / 2.],
                0.,
            )
        }
        (
            FixtureKind::Spacer {
                thickness_mm,
                length_mm,
            },
            FixturePosition::Free {
                center_mm,
                angle_deg,
            },
        ) => rectangle(
            *center_mm,
            [thickness_mm / 2., length_mm / 2.],
            angle_deg.to_radians(),
        ),
        _ => return Err("the position does not suit the fixture".into()),
    })
}

/// The rigid map of a setup's scope onto its table: world points to table
/// coordinates. `z_mm` is added last; it puts the scope's lowest point at
/// the placement lift, so it is found from the evaluated geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TableMap {
    pub origin: [f64; 3],
    /// Base plane x, y and normal in world coordinates.
    pub axes: [[f64; 3]; 3],
    pub flip: bool,
    pub rotation_rad: f64,
    pub position_mm: [f64; 2],
    pub z_mm: f64,
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
impl TableMap {
    /// The base plane of a setup: the frame plane, or world XY for Parts.
    /// `z_mm` starts at 0; see [`TableMap::seated`].
    pub fn new(
        document: &Document,
        parameters: &EvaluatedParameters,
        setup: &FixtureSetup,
    ) -> Result<Self, DocumentError> {
        let (origin, axes) = match &setup.scope {
            SetupScope::Frame { frame } => {
                let f = super::super::read_frame(document, *frame)?.evaluate(parameters)?;
                (f.origin, [f.u, f.v, f.n])
            }
            SetupScope::Parts { .. } => ([0.; 3], [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]),
        };
        let p = &setup.placement;
        Ok(Self {
            origin,
            axes,
            flip: p.flip,
            rotation_rad: p.rotation_deg.to_radians(),
            position_mm: p.position_mm,
            z_mm: 0.,
        })
    }
    /// A world point in table coordinates.
    pub fn apply(&self, world: [f64; 3]) -> [f64; 3] {
        let d = [
            world[0] - self.origin[0],
            world[1] - self.origin[1],
            world[2] - self.origin[2],
        ];
        let [mut x, mut y, mut z] = self.axes.map(|a| dot(a, d));
        if self.flip {
            (y, z) = (-y, -z);
        }
        let (s, c) = self.rotation_rad.portable_sin_cos();
        (x, y) = (c * x - s * y, s * x + c * y);
        [
            x + self.position_mm[0],
            y + self.position_mm[1],
            z + self.z_mm,
        ]
    }
    /// A world direction in table coordinates.
    pub fn direction(&self, world: [f64; 3]) -> [f64; 3] {
        let (p, o) = (
            self.apply([
                self.origin[0] + world[0],
                self.origin[1] + world[1],
                self.origin[2] + world[2],
            ]),
            self.apply(self.origin),
        );
        [p[0] - o[0], p[1] - o[1], p[2] - o[2]]
    }
    /// The map lowered or raised so `lowest_z` (the smallest table z of the
    /// scope before seating) ends at the placement lift.
    pub fn seated(mut self, lowest_z: f64, lift_mm: f64) -> Self {
        self.z_mm += lift_mm - lowest_z;
        self
    }
}

fn sub2(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn norm2(a: [f64; 2]) -> f64 {
    dot2(a, a).sqrt()
}
/// Outward unit normals of a counterclockwise convex polygon's edges.
fn normals(p: &[[f64; 2]]) -> Vec<[f64; 2]> {
    (0..p.len())
        .filter_map(|i| {
            let d = sub2(p[(i + 1) % p.len()], p[i]);
            let l = norm2(d);
            (l > 1e-12).then(|| [d[1] / l, -d[0] / l])
        })
        .collect()
}
fn project(p: &[[f64; 2]], axis: [f64; 2]) -> [f64; 2] {
    p.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |r, q| {
        let t = dot2(*q, axis);
        [r[0].min(t), r[1].max(t)]
    })
}
/// Signed distance from a point to a convex counterclockwise polygon
/// (negative inside), with the unit direction from the polygon toward the
/// point.
fn point_polygon(point: [f64; 2], p: &[[f64; 2]]) -> (f64, [f64; 2]) {
    let n = normals(p);
    // Inside: the least deep edge.
    let deepest = n
        .iter()
        .enumerate()
        .map(|(i, nn)| (dot2(sub2(point, p[i]), *nn), *nn))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((d, nn)) = deepest
        && d <= 0.
    {
        return (d, nn);
    }
    let mut best = (f64::INFINITY, [1., 0.]);
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        let ab = sub2(b, a);
        let t = (dot2(sub2(point, a), ab) / dot2(ab, ab).max(1e-300)).clamp(0., 1.);
        let q = [a[0] + ab[0] * t, a[1] + ab[1] * t];
        let d = sub2(point, q);
        let l = norm2(d);
        if l < best.0 {
            best = (
                l,
                if l > 1e-12 {
                    [d[0] / l, d[1] / l]
                } else {
                    [1., 0.]
                },
            );
        }
    }
    best
}
/// The separation of two convex outlines: positive is the clear gap,
/// negative the penetration depth. Polygon pairs are separated along their
/// edge normals, so the gap of a face and a fixture is measured square to
/// the face. The direction points from `b` toward `a`.
pub fn separation(a: &Outline, b: &Outline) -> (f64, [f64; 2]) {
    match (a, b) {
        (
            Outline::Circle {
                center: ca,
                radius_mm: ra,
            },
            Outline::Circle {
                center: cb,
                radius_mm: rb,
            },
        ) => {
            let d = sub2(*ca, *cb);
            let l = norm2(d);
            let dir = if l > 1e-12 {
                [d[0] / l, d[1] / l]
            } else {
                [1., 0.]
            };
            (l - ra - rb, dir)
        }
        (Outline::Circle { center, radius_mm }, Outline::Polygon(p)) => {
            let (d, dir) = point_polygon(*center, p);
            (d - radius_mm, dir)
        }
        (Outline::Polygon(_), Outline::Circle { .. }) => {
            let (d, dir) = separation(b, a);
            (d, [-dir[0], -dir[1]])
        }
        (Outline::Polygon(pa), Outline::Polygon(pb)) => {
            let mut best = (f64::NEG_INFINITY, [1., 0.]);
            for axis in normals(pa).into_iter().chain(normals(pb)) {
                let (ia, ib) = (project(pa, axis), project(pb, axis));
                for (gap, dir) in [(ia[0] - ib[1], axis), (ib[0] - ia[1], [-axis[0], -axis[1]])] {
                    if gap > best.0 {
                        best = (gap, dir);
                    }
                }
            }
            best
        }
    }
}

/// A member's outline on the table, measured from the evaluated solid:
/// the convex hull of its vertices projected on the table plane when that
/// hull reaches the solid's exact extents square to and along the member
/// axis (planar-faced sections, mitred or square), else the solid's
/// bounding rectangle in the member axis frame (round and curved
/// sections, conservative at angled ends).
#[derive(Clone, Debug, PartialEq)]
pub struct MemberFootprint {
    pub part: EntityId,
    pub name: String,
    /// Counterclockwise convex outline in table coordinates.
    pub outline: Vec<[f64; 2]>,
    /// Unit member axis in the table plane (table x for members square to
    /// the table).
    pub axis: [f64; 2],
    /// Where axial stations start: the outline's lowest axial coordinate.
    pub start_mm: f64,
    pub length_mm: f64,
    /// Whether the outline is the exact vertex hull.
    pub exact: bool,
    pub z_mm: [f64; 2],
}
impl MemberFootprint {
    pub fn outline(&self) -> Outline {
        Outline::Polygon(self.outline.clone())
    }
    /// Length along the axis.
    pub fn length(&self) -> f64 {
        self.length_mm
    }
    /// Axial coordinate of a table point from the member's first end.
    pub fn station(&self, p: [f64; 2]) -> f64 {
        dot2(p, self.axis) - self.start_mm
    }
}
/// The counterclockwise convex hull of points, without collinear points.
pub fn convex_hull(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    if p.len() < 3 {
        return p;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut hull: Vec<[f64; 2]> = vec![];
    for q in &p {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], *q) <= 1e-9 {
            hull.pop();
        }
        hull.push(*q);
    }
    let lower = hull.len() + 1;
    for q in p.iter().rev().skip(1) {
        while hull.len() >= lower && cross(hull[hull.len() - 2], hull[hull.len() - 1], *q) <= 1e-9 {
            hull.pop();
        }
        hull.push(*q);
    }
    hull.pop();
    hull
}

/// A face contact of a fixture with a convex member outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceContact {
    /// Clear gap from the face, measured square to it.
    pub gap_mm: f64,
    /// The face's outward unit normal, from the member toward the fixture.
    pub normal: [f64; 2],
    /// The middle of the contact patch on the face.
    pub at: [f64; 2],
}
/// Where a fixture touches a face of a convex member outline: a member edge
/// whose line the whole fixture lies outside of, within `tolerance_mm`,
/// and a contact patch on that edge. The patch is the part of the fixture
/// within `band_mm` of its nearest distance to the edge line: a round peg's
/// tangent point, or the face of a block. A fixture meeting only a corner
/// of the outline, such as the long point of a mitre, touches no face.
pub fn face_contact(
    member: &[[f64; 2]],
    fixture: &Outline,
    tolerance_mm: f64,
    band_mm: f64,
) -> Option<FaceContact> {
    let n = member.len();
    let mut best: Option<FaceContact> = None;
    for i in 0..n {
        let (a, b) = (member[i], member[(i + 1) % n]);
        let d = sub2(b, a);
        let l = norm2(d);
        if l < 1e-12 {
            continue;
        }
        let t = [d[0] / l, d[1] / l];
        let normal = [t[1], -t[0]];
        let off = |p: [f64; 2]| dot2(sub2(p, a), normal);
        let (e0, e1) = (dot2(a, t), dot2(b, t));
        let (gap, lo, hi, needed) = match fixture {
            Outline::Circle { center, radius_mm } => {
                let s = dot2(*center, t);
                (off(*center) - radius_mm, s.max(e0), s.min(e1), -1e-6)
            }
            Outline::Polygon(p) => {
                let gap = p.iter().map(|q| off(*q)).fold(f64::INFINITY, f64::min);
                let (f0, f1) = p
                    .iter()
                    .filter(|q| off(**q) <= gap + band_mm)
                    .map(|q| dot2(*q, t))
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(x, y), v| {
                        (x.min(v), y.max(v))
                    });
                (gap, f0.max(e0), f1.min(e1), 1e-6)
            }
        };
        if gap < -band_mm || gap > tolerance_mm + band_mm || hi - lo <= needed {
            continue;
        }
        let mid = (lo + hi) / 2. - e0;
        let contact = FaceContact {
            gap_mm: gap.max(0.),
            normal,
            at: [a[0] + t[0] * mid, a[1] + t[1] * mid],
        };
        if best.is_none_or(|c| contact.gap_mm < c.gap_mm) {
            best = Some(contact);
        }
    }
    best
}

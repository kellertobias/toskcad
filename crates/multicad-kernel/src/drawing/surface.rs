//! Material designs on the nearest uncut faces of a drawing.
//! Use the native projection's bounded chords for the paint boundary only.
//! The analytic edges remain unchanged for export, snapping and dimensions.
use super::*;
use multicad_precision::PortableMath as _;
use multicad_rust_kernel::{planar_projection::Body, section_hatch};

/// The interval removed by a finite cylindrical tool along a viewing ray.
/// Intersect its radial span with its end planes for blind and through cuts.
struct Bore {
    ends: [[f64; 3]; 2],
    axis: [f64; 3],
    radius: f64,
}

impl Bore {
    fn interval(&self, [x, y]: [f64; 2]) -> Option<[f64; 2]> {
        let [[a, b, z], end] = self.ends;
        let [u, v, w] = self.axis;
        let (x, y) = (x - a, y - b);
        let along = x * u + y * v;
        let height = (end[0] - a) * u + (end[1] - b) * v + (end[2] - z) * w;
        let mut lo = f64::NEG_INFINITY;
        let mut hi = f64::INFINITY;
        if w.abs() > 1e-12 {
            let t0 = -along / w;
            let t1 = (height - along) / w;
            lo = t0.min(t1);
            hi = t0.max(t1);
        } else if along <= 0f64.min(height) || along >= 0f64.max(height) {
            return None;
        }
        let length2 = u * u + v * v;
        if length2 > 1e-24 {
            let discriminant = self.radius * self.radius * length2 - (x * v - y * u).powi(2);
            if discriminant <= 0. {
                return None;
            }
            let delta = discriminant.sqrt();
            lo = lo.max((w * along - delta) / length2);
            hi = hi.min((w * along + delta) / length2);
        } else if x * x + y * y >= self.radius * self.radius {
            return None;
        }
        (lo < hi).then_some([z + lo, z + hi])
    }
}

enum Depth {
    Member(Box<dyn scene::Member>),
    Planar(Body),
    Machined(Box<Depth>, Vec<Bore>),
    Sphere([f64; 3], f64),
}

impl Depth {
    fn new(solid: &Solid, frame: PlaneFrame) -> Result<Self, GeometryError> {
        let view = scene::View::new(frame);
        if let Some(member) = scene::member(solid, &view) {
            return member.map(Self::Member);
        }
        if let Some((sphere, placement)) = solid.sphere_body() {
            return Ok(Self::Sphere(
                view.point(placement.origin),
                sphere.radius_mm(),
            ));
        }
        if let Some((stock, cuts)) = solid.drawing_circular_cuts() {
            let stock = Box::new(Self::new(&stock, frame)?);
            let bores = cuts
                .into_iter()
                .map(|cut| Bore {
                    ends: cut.centers.map(|p| view.point(p)),
                    axis: view.vector(cut.outward),
                    radius: cut.radius,
                })
                .collect();
            return Ok(Self::Machined(stock, bores));
        }
        let (mut bodies, _) = planar::prepare(&[DrawingSolid { solid, hatch: None }], frame)?;
        Ok(Self::Planar(bodies.remove(0)))
    }

    fn intervals(&self, p: [f64; 2]) -> Result<Vec<[f64; 2]>, GeometryError> {
        let [x, y] = p;
        match self {
            Self::Member(member) => {
                let [lo, hi] = member.bounds();
                if (0..2).any(|i| p[i] < lo[i] || p[i] > hi[i]) {
                    return Ok(vec![]);
                }
                member.sight(p)
            }
            Self::Sphere([u, v, z], r) => {
                let h = r * r - (x - u) * (x - u) - (y - v) * (y - v);
                Ok(if h > 0. {
                    vec![[z - h.sqrt(), z + h.sqrt()]]
                } else {
                    vec![]
                })
            }
            Self::Machined(stock, bores) => {
                let mut spans = stock.intervals(p)?;
                for [a, b] in bores.iter().filter_map(|bore| bore.interval(p)) {
                    spans = spans
                        .into_iter()
                        .flat_map(|[lo, hi]| [[lo, hi.min(a)], [lo.max(b), hi]])
                        .filter(|[lo, hi]| hi - lo > 1e-8)
                        .collect();
                }
                Ok(spans)
            }
            Self::Planar(body) => {
                let mut hits = vec![];
                for face in &body.faces {
                    let [a, b, c] = face.normal;
                    if c.abs() < 1e-12 {
                        continue;
                    }
                    // Even-odd across all trims, including holes.
                    let mut inside = false;
                    for &index in &face.edges {
                        let [[u, v, _], [s, t, _]] = body.edges[index];
                        if (v > y) != (t > y) && x < u + (s - u) * (y - v) / (t - v) {
                            inside = !inside;
                        }
                    }
                    if inside {
                        let [u, v, z] = face.point;
                        hits.push(z - ((x - u) * a + (y - v) * b) / c);
                    }
                }
                hits.sort_unstable_by(f64::total_cmp);
                Ok(hits.as_chunks::<2>().0.to_vec())
            }
        }
    }
}

fn detail_boundary(
    options: DrawingProjection,
    view: &DrawingView,
) -> Result<Vec<[[f64; 2]; 2]>, GeometryError> {
    let center = view.detail_center();
    let points = if let Some(crop) = view.detail_crop().filter(|c| c.rectangular()) {
        let [u, v] = crop.half_size();
        [[-u, -v], [u, -v], [u, v], [-u, v]]
            .map(|[x, y]| [x + center[0], y + center[1]])
            .to_vec()
    } else if let Some(([u, v], radius)) = options.detail {
        let n = (std::f64::consts::PI
            / (1. - options.chord_tolerance_mm.min(radius) / radius).portable_acos())
        .ceil()
        .max(16.) as usize;
        if n > options.maximum_points as usize {
            return Err(err(
                GeometryErrorKind::Limit,
                "Surface detail exceeds drawing point budget",
            ));
        }
        (0..n)
            .map(|i| {
                let (s, c) = (std::f64::consts::TAU * i as f64 / n as f64).portable_sin_cos();
                [u + c * radius, v + s * radius]
            })
            .collect()
    } else {
        return Ok(vec![]);
    };
    Ok((0..points.len())
        .map(|i| [points[i], points[(i + 1) % points.len()]])
        .collect())
}

/// Return just the painted surfaces. All sources, even unstyled ones, occlude
/// those behind. Plan views may cut different walls at different heights.
pub fn project_surface_hatches(
    solids: &[DrawingSolid<'_>],
    options: DrawingProjection,
    view: &DrawingView,
    outlines: &[ProjectedVector],
    styles: &[Option<DrawingHatch>],
    cuts: &[Option<f64>],
) -> Result<Vec<ProjectedVector>, GeometryError> {
    if styles.len() != solids.len() || cuts.len() != solids.len() {
        return Err(err(
            GeometryErrorKind::Input,
            "Missing drawing surface sources",
        ));
    }
    if options.section_only || styles.iter().all(Option::is_none) {
        return Ok(vec![]);
    }
    let members = projection_members(solids)
        .into_iter()
        .map(|(i, solid)| Ok((i, Depth::new(solid, options.frame)?)))
        .collect::<Result<Vec<_>, GeometryError>>()?;
    let edges = outlines
        .iter()
        .filter(|v| matches!(v.role, VectorRole::Visible | VectorRole::Section))
        .flat_map(|v| v.preview_mm.windows(2).map(|p| [p[0], p[1]]))
        .chain(detail_boundary(options, view)?);
    let mut work = 20_000_000usize;
    let crop = view.detail_crop();
    let regions = section_hatch::visible_regions(
        edges,
        |p| {
            work = work.checked_sub(members.len()).ok_or_else(|| {
                err(
                    GeometryErrorKind::Limit,
                    "Drawing surface visibility budget exceeded",
                )
            })?;
            let mut nearest = f64::NEG_INFINITY;
            let mut owner = None;
            for (i, body) in &members {
                let cut = cuts[*i].unwrap_or(f64::INFINITY);
                let back = options
                    .section_depth_mm
                    .map_or(f64::NEG_INFINITY, |d| cut - d);
                for [lo, hi] in body.intervals(p)? {
                    let z = hi.min(cut);
                    if lo >= cut
                        || z <= nearest
                        || z < back
                        || crop.is_some_and(|c| !c.contains([p[0], p[1], z], 1e-7))
                    {
                        continue;
                    }
                    nearest = z;
                    // The section pass owns the cut, even with no cut pattern.
                    owner = (hi <= cut && styles[*i].is_some()).then_some(*i);
                }
            }
            Ok(owner)
        },
        |cause| match cause {
            section_hatch::HatchError::Limit => err(
                GeometryErrorKind::Limit,
                "Drawing surface subdivision exceeds the geometry budget",
            ),
            section_hatch::HatchError::Invalid => err(
                GeometryErrorKind::InvalidResult,
                "Invalid drawing surface boundary",
            ),
        },
    )?;
    let mut curves = (options.maximum_curves as usize).saturating_sub(outlines.len());
    let mut points = (options.maximum_points as usize)
        .saturating_sub(outlines.iter().map(|v| v.preview_mm.len()).sum());
    let mut budget = section_hatch::Budget::default();
    let mut result = vec![];
    for (i, region) in regions {
        if let Some(style) = styles[i] {
            result.extend(section::publish_region(
                i,
                style,
                section_hatch::Region::Surface(&region),
                1e-7,
                &mut curves,
                &mut points,
                &mut budget,
            )?);
        }
    }
    Ok(result)
}

#[test]
fn bore_depth_respects_end_planes_and_the_cylindrical_wall() {
    let axial = Bore {
        ends: [[0., 0., 12.], [0., 0., 6.]],
        axis: [0., 0., 1.],
        radius: 3.,
    };
    assert_eq!(axial.interval([1., 2.]), Some([6., 12.]));
    assert_eq!(axial.interval([3., 1.]), None);
    let sideways = Bore {
        ends: [[0., 0., 9.], [10., 0., 9.]],
        axis: [-1., 0., 0.],
        radius: 5.,
    };
    assert_eq!(sideways.interval([1., 3.]), Some([5., 13.]));
    assert_eq!(sideways.interval([11., 0.]), None);
}

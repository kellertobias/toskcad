//! Rebuild unchanged cylindrical cavities in a round-edged rectangular slab.
use super::*;
use crate::geometry::orthogonal_body::DrawingCircularCut;

#[derive(Clone)]
pub(super) struct Cut {
    pub(super) centers: [[f64; 3]; 2],
    pub(super) radius: f64,
    /// Ordered bottom to top. A missing cap is the floor of a blind bore.
    pub(super) caps: [bool; 2],
    pub(super) wall: FaceName,
    pub(super) floor: Option<FaceName>,
}

impl Solid {
    pub(super) fn fillet_drilled_prism(
        &self,
        edges: &[TreatmentEdge],
        treatment: EdgeTreatment,
        feature: EntityId,
        policy: GeometryPolicy,
        topology: &TopologySnapshot,
        smooth: bool,
    ) -> Option<Result<Self, GeometryError>> {
        let EdgeTreatment::Fillet { radius_mm } = treatment else {
            return None;
        };
        let (stock, cuts) = self.drawing_circular_cuts()?;
        let views = stock.prism_views(topology).ok()?;
        let faces = self.faces().ok()?;
        let tolerance = policy.linear_tolerance_mm;
        for mut prism in views {
            // Clearance from each offset line certifies the whole cylinder
            // stays inside a rectangular section throughout the blend.
            if prism.rings.len() != 1
                || prism.ring.len() != 4
                || !prism
                    .ring
                    .iter()
                    .all(|edge| matches!(edge, Seg::Line { .. }))
                || cuts
                    .iter()
                    .any(|cut| dot(cut.outward, prism.frame.normal()).abs() < 1. - 1e-10)
            {
                continue;
            }
            let picks = edges.iter().map(|edge| {
                let geometry = topology
                    .elements
                    .iter()
                    .find(|e| e.key == edge.key)?
                    .geometry?;
                match prism.pick(geometry, tolerance)? {
                    cap @ Pick::Cap(..) => Some(cap),
                    Pick::Side(_) => None,
                }
            });
            let Some(picks) = picks.collect::<Option<Vec<_>>>() else {
                continue;
            };
            let scoped = cuts.iter().map(|cut| {
                let cut = cap_cut(&prism, cut, &faces, topology, tolerance)?;
                if !clears_treatment(&prism, &cut, &picks, radius_mm, policy.minimum_feature_mm) {
                    return Err(refused(
                        "The fillet is too close to a drilled hole. Reduce its radius or select a different edge.",
                    ));
                }
                Ok(cut)
            });
            return Some(scoped.collect::<Result<Vec<_>, _>>().and_then(|cuts| {
                prism.drilled = cuts;
                treat_prism(&prism, edges, &picks, treatment, feature, policy, smooth)
            }));
        }
        None
    }
}

fn clears_treatment(prism: &Prism, cut: &Cut, picks: &[Pick], radius: f64, margin: f64) -> bool {
    let [x, y, _] = cut.centers[0];
    let band = radius + margin;
    let reaches = [
        cut.centers[0][2] <= prism.span[0] + band,
        cut.centers[1][2] >= prism.span[1] - band,
    ];
    prism.ring.iter().enumerate().all(|(i, &edge)| {
        let start = edge.start();
        let clearance = profile::dot(profile::sub([x, y], start), edge.inward(start));
        let treated = picks
            .iter()
            .any(|pick| matches!(*pick, Pick::Cap(level, side) if side == i && reaches[level]));
        let inset = if treated { radius } else { 0. };
        clearance >= cut.radius + inset + margin
    })
}

fn cap_cut(
    prism: &Prism,
    cut: &DrawingCircularCut,
    faces: &[Face],
    topology: &TopologySnapshot,
    tolerance: f64,
) -> Result<Cut, GeometryError> {
    let [bottom, top] = prism.span;
    let mut centers = cut.centers.map(|p| prism.local(p));
    let mut caps = cut.faces.map(|face| face.is_some());
    if centers[0][2] > centers[1][2] {
        centers.swap(0, 1);
        caps.swap(0, 1);
    }
    if (0..2).any(|axis| (centers[0][axis] - centers[1][axis]).abs() > tolerance)
        || caps[0] && (centers[0][2] - bottom).abs() > tolerance
        || caps[1] && (centers[1][2] - top).abs() > tolerance
        || !caps[0] && centers[0][2] <= bottom + tolerance
        || !caps[1] && centers[1][2] >= top - tolerance
    {
        return Err(refused(
            "The drillings must open on the slab faces above and below the rim",
        ));
    }
    let named = |center: [f64; 3], planar: bool, area: f64| {
        let mut matched = faces.iter().filter(|face| {
            planar == face.plane.is_some()
                && norm_between(face.center_mm, center) <= tolerance
                && (face.area_mm2 - area).abs() <= tolerance * area.max(1.)
        });
        let candidate = matched.next().and_then(|f| face(topology, f.index));
        match (candidate, matched.next()) {
            (Some(candidate), None) => Ok(source_name(Some(candidate))),
            _ => Err(refused(
                "The original drilled faces could not be matched uniquely",
            )),
        }
    };
    let midpoint = std::array::from_fn(|i| cut.centers[0][i].midpoint(cut.centers[1][i]));
    let length = centers[1][2] - centers[0][2];
    let wall = named(midpoint, false, std::f64::consts::TAU * cut.radius * length)?;
    let floor = if cut.faces[1].is_none() {
        Some(named(
            cut.centers[1],
            true,
            std::f64::consts::PI * cut.radius.powi(2),
        )?)
    } else {
        None
    };
    // Both ends use the same local axis and exact cap levels.
    let [x, y, _] = centers[0];
    centers[1][..2].copy_from_slice(&[x, y]);
    for (level, z) in [bottom, top].into_iter().enumerate() {
        if caps[level] {
            centers[level][2] = z;
        }
    }
    Ok(Cut {
        centers,
        caps,
        radius: cut.radius,
        wall,
        floor,
    })
}

fn norm_between(a: [f64; 3], b: [f64; 3]) -> f64 {
    let delta = std::array::from_fn(|i| a[i] - b[i]);
    dot(delta, delta).sqrt()
}

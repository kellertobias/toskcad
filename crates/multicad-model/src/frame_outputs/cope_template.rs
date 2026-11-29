//! Cope wrap templates (CAD-443): the intersection curve of a coped round
//! branch end, unrolled around the branch tube.
//!
//! Every sample is measured on the member Part's exact cut solid. For an
//! angle `θ` around the branch axis, the plane through the axis that
//! contains the direction `e(θ) = cos θ x + sin θ y` (section width `x`,
//! height `y`) is crossed with the solid's boundary edges; each crossing
//! is solved on the exact edge curve. On the half plane toward `e(θ)`, the
//! crossings on the outside wall are where the saddle edge and the square
//! far end meet it, and the one nearest the coped end is the saddle edge.
//! Its axial position is the cut at `θ`.
//!
//! The depth at `θ` is measured along the axis from the cope tip (the
//! saddle point reaching farthest toward the joint) back into the tube.
//! Unrolled on the outside circumference, the template's x is the arc
//! length `R θ` and its y is that depth, so the template's top edge is the
//! square tube end through the tip and the cut line hangs below it.
use crate::{MemberRecord, Model, ModelError, error};
use multicad_core::{
    document::{Document, EntityId},
    materials::ProfileShape,
    model::{self, ConnectionKind, MemberEnd},
};
use multicad_precision::PortableMath as _;
use std::f64::consts::TAU;

/// Template samples per full turn: every half degree.
pub const TEMPLATE_SAMPLES: usize = 720;
/// Rows of the depth table: every 15°.
pub const TABLE_STEP_DEG: f64 = 15.;
/// Edge sampling that only finds where a plane changes side along an
/// edge; the crossings are solved on the exact edge curves.
const SECTION_DEFLECTION_MM: f64 = 0.01;
/// Section points within this distance of the outside radius lie on the
/// outside wall or its edges (they are solved to rounding there).
const ON_WALL_MM: f64 = 1e-6;

/// One sample of a cope's cut line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CopeSample {
    /// Angle around the branch axis from the section +x (width) direction
    /// toward +y (height), in [0, 360).
    pub angle_deg: f64,
    /// Arc length on the outside circumference: `R θ`.
    pub arc_mm: f64,
    /// Cut depth along the axis from the cope tip, ≥ 0.
    pub depth_mm: f64,
    /// The measured saddle point in world millimeters.
    pub point_mm: [f64; 3],
}

/// The wrap template of one coped end of a round branch.
#[derive(Clone, Debug, PartialEq)]
pub struct CopeTemplate {
    pub part: EntityId,
    pub name: String,
    pub stock: EntityId,
    pub designation: String,
    pub end: MemberEnd,
    pub connection: EntityId,
    /// The receiving member Part.
    pub partner: Option<EntityId>,
    /// Branch angle to the receiving axis.
    pub branch_angle_deg: f64,
    pub outside_diameter_mm: f64,
    /// `π D`, the template width.
    pub circumference_mm: f64,
    /// Deepest cut along the axis from the tip.
    pub max_depth_mm: f64,
    /// Angle of the tip (depth 0) and of the deepest point.
    pub tip_angle_deg: f64,
    pub deepest_angle_deg: f64,
    /// World unit directions: the branch axis toward the coped end's far
    /// side (into the tube), and the 0° and 90° directions.
    pub into_tube: [f64; 3],
    pub zero_direction: [f64; 3],
    pub quarter_direction: [f64; 3],
    /// `TEMPLATE_SAMPLES` equally spaced samples from 0°.
    pub samples: Vec<CopeSample>,
}

impl CopeTemplate {
    /// Depth-per-angle rows every `TABLE_STEP_DEG`, 0° to 360° inclusive.
    pub fn depth_table(&self) -> Vec<(f64, f64, f64)> {
        let step = (TABLE_STEP_DEG / 360. * TEMPLATE_SAMPLES as f64).round() as usize;
        (0..=TEMPLATE_SAMPLES / step)
            .map(|k| {
                let s = self.samples[(k * step) % TEMPLATE_SAMPLES];
                (
                    k as f64 * TABLE_STEP_DEG,
                    k as f64 * TABLE_STEP_DEG / 360. * self.circumference_mm,
                    s.depth_mm,
                )
            })
            .collect()
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn mix(a: [f64; 3], s: f64, b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + s * b[i])
}

impl Model {
    /// The wrap template of every coped end of a round member, in cut-list
    /// order (start end before end). Square-section copes and plane cuts
    /// have none.
    pub fn cope_templates(&self, document: &Document) -> Result<Vec<CopeTemplate>, ModelError> {
        let records = self.member_cut_list(document)?;
        let mut out = vec![];
        for r in &records {
            for (index, end) in [MemberEnd::Start, MemberEnd::End].into_iter().enumerate() {
                let e = &r.ends[index];
                if e.kind != Some(ConnectionKind::Cope) || !e.terminates {
                    continue;
                }
                if r.shape != ProfileShape::Round {
                    continue;
                }
                out.push(self.cope_template(document, r, end)?);
            }
        }
        Ok(out)
    }

    fn cope_template(
        &self,
        document: &Document,
        r: &MemberRecord,
        end: MemberEnd,
    ) -> Result<CopeTemplate, ModelError> {
        let id = r.feature;
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|e| error(None, e))?;
        let source = model::read_member(document, id).map_err(|e| error(Some(id), e))?;
        let segment = self
            .snapshot()
            .member_paths
            .get(&id)
            .ok_or_else(|| error(Some(id), "The member was not evaluated"))?;
        let member = model::resolve_member(document, &parameters, &source, *segment)
            .map_err(|e| error(Some(id), e))?;
        let solid = self
            .snapshot()
            .bodies
            .get(&r.part)
            .and_then(|head| self.solid(*head))
            .ok_or_else(|| error(Some(r.part), "The member Part has no solid"))?;
        let radius = member.section.width_mm / 2.;
        let center = member.point([radius, member.section.height_mm / 2.], 0.);
        let f = member.frame;
        let direction = |theta: f64| {
            let (s, c) = theta.portable_sin_cos();
            [0, 1, 2].map(|i| c * f.x[i] + s * f.y[i])
        };
        let planes: Vec<([f64; 3], [f64; 3])> = (0..TEMPLATE_SAMPLES)
            .map(|k| {
                let theta = TAU * k as f64 / TEMPLATE_SAMPLES as f64;
                (center, direction(theta + std::f64::consts::FRAC_PI_2))
            })
            .collect();
        let sections = solid
            .plane_edge_crossings(&planes, SECTION_DEFLECTION_MM)
            .map_err(|cause| {
                error(
                    Some(r.part),
                    format!("The cope template needs the exact cut solid: {cause}"),
                )
            })?;
        // Into the tube from the coped end.
        let sign = if end == MemberEnd::Start { 1. } else { -1. };
        let mut cuts = Vec::with_capacity(TEMPLATE_SAMPLES);
        for (k, points) in sections.iter().enumerate() {
            let theta = TAU * k as f64 / TEMPLATE_SAMPLES as f64;
            let e = direction(theta);
            let found = points
                .iter()
                .filter_map(|&p| {
                    let d = sub(p, center);
                    let along = dot(d, f.axis);
                    let q = mix(d, -along, f.axis);
                    let across = dot(q, e);
                    let off = dot(q, q).sqrt();
                    (across > 0.5 * radius && (off - radius).abs() <= ON_WALL_MM)
                        .then_some((sign * along, p))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let Some(found) = found else {
                return Err(error(
                    Some(r.part),
                    format!(
                        "No outside-wall cut found at {:.1}° around the coped end",
                        theta.to_degrees()
                    ),
                ));
            };
            cuts.push((theta, found));
        }
        let tip = cuts.iter().map(|c| c.1.0).fold(f64::INFINITY, f64::min);
        let samples: Vec<CopeSample> = cuts
            .iter()
            .map(|&(theta, (along, point))| CopeSample {
                angle_deg: theta.to_degrees(),
                arc_mm: radius * theta,
                depth_mm: along - tip,
                point_mm: point,
            })
            .collect();
        let deepest = samples
            .iter()
            .max_by(|a, b| a.depth_mm.total_cmp(&b.depth_mm))
            .copied()
            .ok_or_else(|| error(Some(r.part), "No cope samples"))?;
        let tip_sample = samples
            .iter()
            .min_by(|a, b| a.depth_mm.total_cmp(&b.depth_mm))
            .copied()
            .ok_or_else(|| error(Some(r.part), "No cope samples"))?;
        let record = &r.ends[usize::from(end == MemberEnd::End)];
        Ok(CopeTemplate {
            part: r.part,
            name: r.name.clone(),
            stock: r.stock,
            designation: r.designation.clone(),
            end,
            connection: record
                .connection
                .ok_or_else(|| error(Some(r.part), "The cope has no connection"))?,
            partner: record.partner,
            branch_angle_deg: record.angle_deg,
            outside_diameter_mm: 2. * radius,
            circumference_mm: TAU * radius,
            max_depth_mm: deepest.depth_mm,
            tip_angle_deg: tip_sample.angle_deg,
            deepest_angle_deg: deepest.angle_deg,
            into_tube: f.axis.map(|v| sign * v),
            zero_direction: f.x,
            quarter_direction: f.y,
            samples,
        })
    }
}

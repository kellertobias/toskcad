//! Read-only continuity probes. No sampled values are saved as design intent.
use serde::{Deserialize, Serialize};

pub const STATIONS: usize = 11;
pub const GAP_MM: f64 = 1e-5;
pub const TANGENT_DEG: f64 = 0.1;
pub const CURVATURE_PER_MM: f64 = 1e-4;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeamSample {
    pub point_mm: [f64; 3],
    pub gap_mm: f64,
    pub angle_deg: f64,
    pub curvature_per_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Continuity {
    Gap,
    Position,
    Tangent,
    Curvature,
}
impl SeamSample {
    pub fn grade(self) -> Continuity {
        if self.gap_mm > GAP_MM {
            Continuity::Gap
        } else if self.angle_deg > TANGENT_DEG {
            Continuity::Position
        } else if self.curvature_per_mm > CURVATURE_PER_MM {
            Continuity::Tangent
        } else {
            Continuity::Curvature
        }
    }
}
pub fn validate_samples(samples: &[SeamSample]) -> Result<(), String> {
    if samples.len() != STATIONS
        || samples.iter().any(|s| {
            s.point_mm.iter().any(|x| !x.is_finite())
                || !(0.0..=180.).contains(&s.angle_deg)
                || [s.gap_mm, s.curvature_per_mm]
                    .iter()
                    .any(|x| !x.is_finite() || *x < 0.)
        })
        || samples.windows(2).any(|s| s[0].point_mm == s[1].point_mm)
    {
        return Err("Insufficient independent samples for continuity inspection".into());
    }
    Ok(())
}

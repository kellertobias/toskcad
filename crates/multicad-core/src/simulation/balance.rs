//! Static estimate for one unanchored body. World boxes approximate uniform
//! solid centroids and the support footprint. No display geometry is used.
use super::{FloorForce, ForceResult};
use crate::model::OccurrencePath;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportEdge {
    MinX,
    MaxX,
    MinY,
    MaxY,
}

impl SupportEdge {
    pub const ALL: [Self; 4] = [Self::MinX, Self::MaxX, Self::MinY, Self::MaxY];

    fn axis(self) -> usize {
        match self {
            Self::MinX | Self::MaxX => 0,
            Self::MinY | Self::MaxY => 1,
        }
    }

    fn outward(self) -> f64 {
        match self {
            Self::MinX | Self::MinY => -1.,
            Self::MaxX | Self::MaxY => 1.,
        }
    }
}

#[derive(Debug)]
pub struct Balance {
    pub center_mm: [f64; 3],
    /// World Z of the lowest fixed part, or lowest part if none are fixed.
    pub floor_z_mm: f64,
    pub footprint: Option<Footprint>,
}

#[derive(Debug)]
pub struct Footprint {
    min: [f64; 3],
    max: [f64; 3],
    moments_nm: [f64; 4],
    pub downward: bool,
}

impl Footprint {
    /// Positive means outward, negative restoring, about this edge alone.
    pub fn moment_nm(&self, edge: SupportEdge) -> f64 {
        self.moments_nm[edge as usize]
    }

    pub fn critical_edge(&self) -> SupportEdge {
        SupportEdge::ALL
            .into_iter()
            .max_by(|a, b| self.moment_nm(*a).total_cmp(&self.moment_nm(*b)))
            .expect("four footprint edges")
    }

    pub fn segment_mm(&self, edge: SupportEdge) -> [[f64; 3]; 2] {
        let axis = edge.axis();
        let side = if edge.outward() > 0. {
            self.max
        } else {
            self.min
        };
        [self.min, self.max].map(|mut p| {
            p[axis] = side[axis];
            p
        })
    }
}

impl ForceResult {
    /// Include every occurrence in the study, even if hidden, disconnected
    /// or fixed. External forces affect moments but never shift mass.
    pub fn balance(
        &self,
        world_bounds: impl Fn(&OccurrencePath) -> Option<[[f64; 3]; 2]>,
    ) -> Result<Balance, &'static str> {
        const MISSING: &str = "Complete the mass and load data for every part.";
        const RANGE: &str = "Balance is outside the calculation range.";
        const BOUNDS: &str = "Native part bounds are missing or invalid.";
        let total = self.body.total_mass_kg.ok_or(MISSING)?;
        let force = self.body.total_force_n.ok_or(MISSING)?;
        let mut center_mm = [0.; 3];
        let mut loads = Vec::with_capacity(self.body.loads.len());
        let mut supports = vec![];
        let mut floor_z_mm = f64::INFINITY;
        for row in &self.body.loads {
            let load = row.load.as_ref().map_err(|_| MISSING)?;
            let [lo, hi] = world_bounds(&row.path).ok_or(BOUNDS)?;
            if !(0..3).all(|i| lo[i].is_finite() && hi[i].is_finite() && hi[i] > lo[i]) {
                return Err(BOUNDS);
            }
            let position_mm = std::array::from_fn(|i| lo[i].midpoint(hi[i]));
            for i in 0..3 {
                center_mm[i] += position_mm[i] * (load.mass_kg / total);
            }
            loads.push(FloorForce {
                position_mm,
                force_n: load.force_n,
            });
            if self.fixed.contains(&row.path) {
                supports.push([lo, hi]);
                floor_z_mm = floor_z_mm.min(lo[2]);
            } else if self.fixed.is_empty() {
                floor_z_mm = floor_z_mm.min(lo[2]);
            }
        }
        if !floor_z_mm.is_finite() || !center_mm.into_iter().all(f64::is_finite) {
            return Err(RANGE);
        }
        let mut balance = Balance {
            center_mm,
            floor_z_mm,
            footprint: None,
        };
        if supports.is_empty() {
            return Ok(balance);
        }
        let mut footprint = Footprint {
            min: [f64::INFINITY, f64::INFINITY, floor_z_mm],
            max: [f64::NEG_INFINITY, f64::NEG_INFINITY, floor_z_mm],
            moments_nm: [0.; 4],
            downward: force[2] < 0.,
        };
        // A rigid group may include a projecting drawer. Only its lowest
        // boxes reach the support plane; allow for kernel rounding in mm.
        for [lo, hi] in supports {
            if lo[2] - floor_z_mm <= 1e-6 {
                for i in 0..2 {
                    footprint.min[i] = footprint.min[i].min(lo[i]);
                    footprint.max[i] = footprint.max[i].max(hi[i]);
                }
            }
        }
        for edge in SupportEdge::ALL {
            let [pivot, _] = footprint.segment_mm(edge);
            let mut moment = 0.;
            for load in &loads {
                let relative = FloorForce {
                    position_mm: std::array::from_fn(|i| load.position_mm[i] - pivot[i]),
                    ..*load
                };
                moment += relative.moment_n_mm(edge.axis()) * edge.outward() / 1000.;
            }
            if !moment.is_finite() {
                return Err(RANGE);
            }
            footprint.moments_nm[edge as usize] = moment;
        }
        balance.footprint = Some(footprint);
        Ok(balance)
    }
}

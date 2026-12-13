//! Static connection demand at a rigid link. A unique cut determines the
//! resultant but not its detailed distribution over the connection.
use super::{ForceResult, ForceStudy, forces::connected, positive};
use crate::model::OccurrencePath;
use multicad_precision::PortableMath as _;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionCheck {
    pub link: [OccurrencePath; 2],
    /// World axis normal to the interface (X = 0, Y = 1, Z = 2).
    pub axis: usize,
    pub kind: ConnectionKind,
    /// Occurrences colored by this check's utilization. Display only:
    /// assigning a marker never creates a rigid link or changes the load.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub markers: BTreeSet<OccurrencePath>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConnectionKind {
    Library {
        install: super::catalog::Installation,
    },
    Screws {
        count: u32,
        shear_each_n: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        row: Option<ScrewRow>,
    },
    Weld {
        /// Effective length and throat, not leg size.
        length_mm: f64,
        throat_mm: f64,
        shear_mpa: Option<f64>,
    },
}

/// Single rigid, equally loaded screw row centered at the interface.
/// Capacities are per installed screw on a consistent design basis.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScrewRow {
    /// World direction of the row and its parallel compression line.
    pub axis: usize,
    /// Effective distance to compressive contact on the loaded side.
    pub lever_mm: f64,
    /// Effective local shear-to-bending arm, not the payload offset.
    pub eccentricity_mm: f64,
    pub pullout_n: f64,
    pub tensile_n: f64,
    pub head_n: f64,
    pub bending_nm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrewDemand {
    pub tension_n: f64,
    pub bending_nm: f64,
    pub pullout: f64,
    pub tensile: f64,
    pub head: f64,
    pub bending: f64,
    /// Linear screening index, not a product-specific failure envelope.
    pub combined: f64,
}

impl ScrewRow {
    fn validate(self, normal: usize) -> Result<(), String> {
        if self.axis > 2 || self.axis == normal {
            return Err("Choose a screw row perpendicular to the screw axis.".into());
        }
        if ![
            self.lever_mm,
            self.pullout_n,
            self.tensile_n,
            self.head_n,
            self.bending_nm,
        ]
        .into_iter()
        .all(positive)
            || !self.eccentricity_mm.is_finite()
            || self.eccentricity_mm < 0.
        {
            return Err(
                "Enter positive screw limits and contact arm. The bending arm may be zero.".into(),
            );
        }
        Ok(())
    }

    fn evaluate(
        self,
        count: u32,
        shear: f64,
        shear_ratio: f64,
        separation: f64,
        moment: [f64; 3],
    ) -> Result<ScrewDemand, String> {
        // Only the component parallel to this row can be balanced by
        // equal tension and a single parallel line of compression.
        let opening = moment[self.axis].abs();
        if moment
            .iter()
            .enumerate()
            .any(|(i, m)| i != self.axis && m.abs() > 1e-10 * opening.max(1.))
        {
            return Err("Twisting or off-axis moment requires a screw group analysis.".into());
        }
        // Equilibrium about the compression line (NASA RP-1228, fastener
        // groups). Ignore any beneficial clamping from compressive loads.
        let tension_n = (separation.max(0.) + opening * 1000. / self.lever_mm) / f64::from(count);
        let bending_nm = shear * self.eccentricity_mm / 1000.;
        let pullout = tension_n / self.pullout_n;
        let tensile = tension_n / self.tensile_n;
        let head = tension_n / self.head_n;
        let bending = bending_nm / self.bending_nm;
        // The same axial force crosses three interfaces. Take the weakest
        // one once. This explicit linear rule is a preliminary screen.
        let combined = shear_ratio + pullout.max(tensile).max(head) + bending;
        if ![
            tension_n, bending_nm, pullout, tensile, head, bending, combined,
        ]
        .into_iter()
        .all(f64::is_finite)
        {
            return Err(RANGE.into());
        }
        Ok(ScrewDemand {
            tension_n,
            bending_nm,
            pullout,
            tensile,
            head,
            bending,
            combined,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConnectionDemand {
    pub shear_n: f64,
    pub normal_n: f64,
    pub moment_nm: f64,
    pub screw: Option<ScrewDemand>,
    pub catalog: Option<super::catalog::Comparison>,
    pub per_screw_n: Option<f64>,
    pub line_n_mm: Option<f64>,
    pub stress_mpa: Option<f64>,
    /// Direct shear only. No moment redistribution, pullout, bearing,
    /// combined stress or failure prediction. None without a capacity.
    pub utilization: Option<f64>,
}

const RANGE: &str = "Connection demand is outside the calculation range.";
const AMBIGUOUS: &str = "This connection has more than one load path.";
const STALE: &str = "Recalculate the study before checking connections.";

impl ConnectionCheck {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.axis > 2 {
            return Err("Choose X, Y or Z as the connection normal.".into());
        }
        match self.kind {
            ConnectionKind::Library { install } => {
                if self.markers.len() != 1 {
                    return Err("Choose one library screw.".into());
                }
                install.rating()?;
            }
            ConnectionKind::Screws {
                count,
                shear_each_n,
                row,
            } => {
                if let Some(row) = row {
                    row.validate(self.axis)?;
                    if shear_each_n.is_none() {
                        return Err("Enter a shear limit for the combined screw check.".into());
                    }
                }
                if count == 0 || !shear_each_n.is_none_or(positive) {
                    return Err(
                        "Enter a positive screw count and optional positive shear capacity.".into(),
                    );
                }
            }
            ConnectionKind::Weld {
                length_mm,
                throat_mm,
                shear_mpa,
            } => {
                if !positive(length_mm)
                    || !positive(throat_mm)
                    || !positive(length_mm * throat_mm)
                    || !shear_mpa.is_none_or(positive)
                {
                    return Err(
                        "Enter positive weld length, throat and optional shear strength.".into(),
                    );
                }
            }
        }
        Ok(())
    }

    fn demand(
        &self,
        force: [f64; 3],
        moment: [f64; 3],
        outward: f64,
    ) -> Result<ConnectionDemand, String> {
        let [x, y, z] = moment;
        let moment_nm = x.portable_hypot(y).portable_hypot(z);
        let shear_n = force[(self.axis + 1) % 3].portable_hypot(force[(self.axis + 2) % 3]);
        let mut demand = ConnectionDemand {
            normal_n: force[self.axis].abs(),
            shear_n,
            moment_nm,
            screw: None,
            catalog: None,
            per_screw_n: None,
            line_n_mm: None,
            stress_mpa: None,
            utilization: None,
        };
        match self.kind {
            ConnectionKind::Library { install } => {
                demand.catalog =
                    Some(install.compare(self.axis, shear_n, force[self.axis], moment)?);
            }
            ConnectionKind::Screws {
                count,
                shear_each_n,
                row,
            } => {
                // Equal direct share, NASA RP-1228, Loads on a Fastener Group.
                let each = shear_n / f64::from(count);
                demand.per_screw_n = Some(each);
                demand.utilization = shear_each_n.map(|capacity| each / capacity);
                if let Some(row) = row {
                    if demand.normal_n > 0. && outward == 0. {
                        return Err("Cannot determine the direction of screw withdrawal.".into());
                    }
                    demand.screw = Some(row.evaluate(
                        count,
                        each,
                        demand.utilization.ok_or(RANGE)?,
                        force[self.axis] * outward.signum(),
                        moment,
                    )?);
                }
            }
            ConnectionKind::Weld {
                length_mm,
                throat_mm,
                shear_mpa,
            } => {
                // Effective throat area per ANSI/AISC 360-16 §J2.2a.
                let stress = shear_n / (length_mm * throat_mm);
                demand.line_n_mm = Some(shear_n / length_mm);
                demand.stress_mpa = Some(stress);
                demand.utilization = shear_mpa.map(|capacity| stress / capacity);
            }
        }
        if ![demand.normal_n, shear_n, moment_nm]
            .into_iter()
            .chain(demand.per_screw_n)
            .chain(demand.line_n_mm)
            .chain(demand.stress_mpa)
            .chain(demand.utilization)
            .all(f64::is_finite)
        {
            return Err(RANGE.into());
        }
        Ok(demand)
    }
}

impl ForceResult {
    /// Remove one link. If either an alternative path or supports on both
    /// sides remain, equilibrium alone cannot isolate this link's share.
    fn free_side(&self, link: &[OccurrencePath; 2]) -> Result<Vec<usize>, String> {
        let rows = &self.body.loads;
        let index: BTreeMap<_, _> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| (&row.path, i))
            .collect();
        let mut edges = vec![vec![]; rows.len()];
        let mut connect = |a: &OccurrencePath, b: &OccurrencePath| -> Result<(), String> {
            let i = *index.get(a).ok_or(STALE)?;
            let j = *index.get(b).ok_or(STALE)?;
            edges[i].push(j);
            edges[j].push(i);
            Ok(())
        };
        for group in &self.groups {
            for pair in group.windows(2) {
                connect(&pair[0], &pair[1])?;
            }
        }
        let mut found = false;
        for [a, b] in &self.source.rigid_links {
            if (a == &link[0] && b == &link[1]) || (b == &link[0] && a == &link[1]) {
                found = true;
            } else {
                connect(a, b)?;
            }
        }
        if !found {
            return Err("Choose a rigid link for the connection check.".into());
        }
        let endpoints = [
            *index.get(&link[0]).ok_or(STALE)?,
            *index.get(&link[1]).ok_or(STALE)?,
        ];
        let mut sides = connected(&edges, &endpoints).into_iter();
        let first = sides.next().ok_or(STALE)?;
        let second = sides.next().ok_or(AMBIGUOUS)?;
        let grounded = |side: &[usize]| side.iter().any(|&i| self.fixed.contains(&rows[i].path));
        match (grounded(&first), grounded(&second)) {
            (true, false) => Ok(second),
            (false, true) => Ok(first),
            (true, true) => Err(AMBIGUOUS.into()),
            (false, false) => Err("No path to a fixed support.".into()),
        }
    }

    /// The interface is approximated by the midpoint of the two bounds'
    /// overlap (or of the nearest faces across a gap). All scoped parts on
    /// the free side contribute, including hidden and merged members.
    pub fn connection_demand(
        &self,
        study: &ForceStudy,
        check: &ConnectionCheck,
        world_bounds: impl Fn(&OccurrencePath) -> Option<[[f64; 3]; 2]>,
    ) -> Result<ConnectionDemand, String> {
        check.validate()?;
        let source = &self.source;
        if source.scope != study.scope
            || source.acceleration_m_s2 != study.acceleration_m_s2
            || source.fixed != study.fixed
            || source.rigid_links != study.rigid_links
            || source.one_part != study.one_part
            || source.inputs != study.inputs
        {
            return Err(STALE.into());
        }
        let free = self.free_side(&check.link)?;
        let bounds = |path: &OccurrencePath| {
            world_bounds(path)
                .filter(|[lo, hi]| {
                    (0..3).all(|i| lo[i].is_finite() && hi[i].is_finite() && lo[i] < hi[i])
                })
                .ok_or("Native part bounds are missing or invalid.")
        };
        let [a, b] = bounds(&check.link[0])?;
        let [c, d] = bounds(&check.link[1])?;
        let joint = if let ConnectionKind::Library { install } = check.kind {
            if !source.connections.contains(check) {
                return Err(STALE.into());
            }
            if free
                .iter()
                .any(|&i| self.body.loads[i].path == check.link[install.receiver])
            {
                return Err("The receiver must be on the supported side of the joint.".into());
            }
            install.check_position(check.axis, [[a, b], [c, d]])?;
            install.origin_mm
        } else {
            [0, 1, 2].map(|i| a[i].max(c[i]).midpoint(b[i].min(d[i])))
        };
        let mut force = [0.; 3];
        let mut moment = [0.; 3];
        // Support-to-free direction is independent of link endpoint order.
        let axis = check.axis;
        let delta = c[axis].midpoint(d[axis]) - a[axis].midpoint(b[axis]);
        let outward = if free
            .iter()
            .any(|&i| self.body.loads[i].path == check.link[1])
        {
            delta
        } else {
            -delta
        };
        for i in free {
            let row = &self.body.loads[i];
            let f = row.load.as_ref().map_err(|_| "Missing load data.")?.force_n;
            let [lo, hi] = bounds(&row.path)?;
            let r = [0, 1, 2].map(|k| (lo[k].midpoint(hi[k]) - joint[k]) / 1000.);
            // Sum signed forces and r × F before taking magnitudes.
            for k in 0..3 {
                let (u, v) = ((k + 1) % 3, (k + 2) % 3);
                force[k] += f[k];
                moment[k] += r[u] * f[v] - r[v] * f[u];
            }
        }
        check.demand(force, moment, outward)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_counts_only_the_weakest_axial_mode_and_rejects_overflow() {
        let row = ScrewRow {
            axis: 0,
            lever_mm: 60.,
            eccentricity_mm: 2.,
            pullout_n: 4000.,
            head_n: 4000.,
            tensile_n: 4000.,
            bending_nm: 6.,
        };
        for limit in [
            ScrewRow {
                pullout_n: 1000.,
                ..row
            },
            ScrewRow {
                head_n: 1000.,
                ..row
            },
            ScrewRow {
                tensile_n: 1000.,
                ..row
            },
        ] {
            let at = |r| {
                limit
                    .evaluate(2, 600., r, 0., [48., 0., 0.])
                    .unwrap()
                    .combined
            };
            assert!(at(0.399) < 1.);
            assert_eq!(at(0.4), 1.);
            assert!(at(0.401) > 1.);
        }
        assert!(row.evaluate(1, f64::MAX, 1., 0., [0.; 3]).is_err());
    }
}

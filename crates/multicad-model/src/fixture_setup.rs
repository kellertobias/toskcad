//! Fixture setups evaluated against the current members (CAD-102): member
//! footprints on the table measured from the evaluated solids, fixture
//! contacts and findings, and weld positions in table coordinates. The
//! report is authored setup guidance; it is not a distortion, strength,
//! clamping or fixture-safety analysis.
use crate::{Model, ModelError, WeldRecord, error};
use multicad_core::{
    document::{Document, DocumentError, EntityId},
    model::{
        self, Analysis, FixtureSetup, FixtureTable, MemberFootprint, SETUP_GUIDANCE, SolveResult,
        TableMap,
    },
};
use multicad_kernel::RigidTransform;

/// A weld of the setup's members, located on the table.
#[derive(Clone, Debug, PartialEq)]
pub struct TableWeld {
    pub weld: EntityId,
    pub mark: String,
    pub step: Option<usize>,
    pub step_note: String,
    /// The joint position in table coordinates.
    pub position_mm: [f64; 3],
}
#[derive(Clone, Debug, PartialEq)]
pub struct FixtureReport {
    pub setup_id: EntityId,
    pub setup_name: String,
    pub table_name: String,
    pub table: FixtureTable,
    pub setup: FixtureSetup,
    /// World to table coordinates, seated at the placement lift.
    pub map: TableMap,
    pub members: Vec<MemberFootprint>,
    pub analysis: Analysis,
    /// Welds joining members of the setup, in authored sequence order.
    pub welds: Vec<TableWeld>,
    /// Members the frame lacks, or findings that do not concern fixtures.
    pub findings: Vec<String>,
    pub guidance: &'static str,
}

fn unit2(v: [f64; 3]) -> [f64; 2] {
    let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if l < 1e-9 {
        [1., 0.]
    } else {
        [v[0] / l, v[1] / l]
    }
}

impl Model {
    /// Member footprints of `setup` in table coordinates, with the map that
    /// seats the lowest member point at the placement lift.
    pub fn fixture_footprints(
        &self,
        document: &Document,
        setup: &FixtureSetup,
    ) -> Result<(TableMap, Vec<MemberFootprint>), ModelError> {
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|e| error(None, e))?;
        let map = TableMap::new(document, &parameters, setup).map_err(|e| error(None, e))?;
        let parts = model::setup_parts(document, setup).map_err(|e| error(None, e))?;
        // Table coordinates of world point p are R p + c.
        let rows_of = |m: &TableMap| -> ([[f64; 3]; 3], [f64; 3]) {
            let cols = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(|e| m.direction(e));
            (
                std::array::from_fn(|i| [cols[0][i], cols[1][i], cols[2][i]]),
                m.apply([0.; 3]),
            )
        };
        let (r, c) = rows_of(&map);
        let mut out = vec![];
        for part in parts {
            let feature = model::member_feature(document, part)
                .ok_or_else(|| error(Some(part), "The placed Part is not a weldment member"))?;
            let segment = self
                .snapshot()
                .member_paths
                .get(&feature)
                .ok_or_else(|| error(Some(feature), "The member was not evaluated"))?;
            let solid = self
                .snapshot()
                .bodies
                .get(&part)
                .and_then(|head| self.solid(*head))
                .ok_or_else(|| error(Some(part), "The member solid was not evaluated"))?;
            let axis_world = [
                segment.end[0] - segment.start[0],
                segment.end[1] - segment.start[1],
                segment.end[2] - segment.start[2],
            ];
            let d = unit2(map.direction(axis_world));
            // Aligned frame in the table plane: member axis, its normal and
            // the table normal.
            let a = [[d[0], d[1], 0.], [-d[1], d[0], 0.], [0., 0., 1.]];
            let mul = |row: [f64; 3]| -> [f64; 3] {
                std::array::from_fn(|j| (0..3).map(|k| row[k] * r[k][j]).sum())
            };
            let transform = RigidTransform {
                rotation: a.map(mul),
                translation_mm: a.map(|row| (0..3).map(|k| row[k] * c[k]).sum()),
            };
            let aligned = solid
                .transformed(transform)
                .map_err(|x| error(Some(part), x))?;
            let b = aligned.bounds().map_err(|x| error(Some(part), x))?;
            let vertices: Vec<[f64; 2]> = aligned
                .display_vertices()
                .map_err(|x| error(Some(part), x))?
                .iter()
                .map(|v| [v.position_mm[0], v.position_mm[1]])
                .collect();
            let hull = model::convex_hull(&vertices);
            let reaches = |f: fn(&[f64; 2]) -> f64, want: f64, max: bool| {
                let got = hull.iter().map(f).fold(
                    if max {
                        f64::NEG_INFINITY
                    } else {
                        f64::INFINITY
                    },
                    |a, v| if max { a.max(v) } else { a.min(v) },
                );
                (got - want).abs() <= 1e-6
            };
            let exact = hull.len() >= 3
                && reaches(|p| p[0], b.min[0], false)
                && reaches(|p| p[0], b.max[0], true)
                && reaches(|p| p[1], b.min[1], false)
                && reaches(|p| p[1], b.max[1], true);
            let local = if exact {
                hull
            } else {
                vec![
                    [b.min[0], b.min[1]],
                    [b.max[0], b.min[1]],
                    [b.max[0], b.max[1]],
                    [b.min[0], b.max[1]],
                ]
            };
            // Back from the aligned frame to table coordinates.
            let back = |p: &[f64; 2]| [p[0] * d[0] - p[1] * d[1], p[0] * d[1] + p[1] * d[0]];
            let name = document
                .get(part)
                .map(|x| x.name.clone())
                .unwrap_or_default();
            out.push(MemberFootprint {
                part,
                name,
                outline: local.iter().map(back).collect(),
                axis: d,
                start_mm: b.min[0],
                length_mm: b.max[0] - b.min[0],
                exact,
                z_mm: [b.min[2], b.max[2]],
            });
        }
        if out.is_empty() {
            return Err(error(None, "The setup places no evaluated members"));
        }
        let lowest = out.iter().map(|m| m.z_mm[0]).fold(f64::INFINITY, f64::min);
        let shift = setup.placement.lift_mm - lowest;
        for m in &mut out {
            m.z_mm = [m.z_mm[0] + shift, m.z_mm[1] + shift];
        }
        Ok((map.seated(lowest, setup.placement.lift_mm), out))
    }

    /// The setup evaluated against the current members and welds.
    pub fn fixture_report(
        &self,
        document: &Document,
        setup_id: EntityId,
    ) -> Result<FixtureReport, ModelError> {
        let e = |x: DocumentError| error(Some(setup_id), x);
        let setup = model::read_fixture_setup(document, setup_id).map_err(e)?;
        let table = model::read_fixture_table(document, setup.table).map_err(e)?;
        let (map, members) = self.fixture_footprints(document, &setup)?;
        let analysis = model::analyze(&table, &setup, &members).map_err(e)?;
        let parts: Vec<EntityId> = members.iter().map(|m| m.part).collect();
        let welds = self
            .weld_schedule(document)?
            .into_iter()
            .enumerate()
            .filter(|(_, w): &(usize, WeldRecord)| w.members.iter().all(|m| parts.contains(m)))
            .map(|(index, w)| TableWeld {
                weld: w.weld,
                mark: w.mark,
                step: Some(index + 1),
                step_note: w.step_note,
                position_mm: map.apply(w.position),
            })
            .collect();
        let mut findings = vec![];
        let size = table.size();
        for m in &members {
            if m.outline
                .iter()
                .any(|p| p[0] < 0. || p[1] < 0. || p[0] > size[0] || p[1] > size[1])
            {
                findings.push(format!("{} reaches past the table edge", m.name));
            }
        }
        let name = |id: EntityId| document.get(id).map(|x| x.name.clone()).unwrap_or_default();
        Ok(FixtureReport {
            setup_id,
            setup_name: name(setup_id),
            table_name: name(setup.table),
            table,
            setup,
            map,
            members,
            analysis,
            welds,
            findings,
            guidance: SETUP_GUIDANCE,
        })
    }

    /// Run the auto-solver on a setup against the current members.
    pub fn solve_fixture_setup(
        &self,
        document: &Document,
        setup_id: EntityId,
        replace_solved: bool,
    ) -> Result<SolveResult, ModelError> {
        let e = |x: DocumentError| error(Some(setup_id), x);
        let setup = model::read_fixture_setup(document, setup_id).map_err(e)?;
        let table = model::read_fixture_table(document, setup.table).map_err(e)?;
        let (_, members) = self.fixture_footprints(document, &setup)?;
        model::solve_fixtures(&table, &setup, &members, replace_solved).map_err(e)
    }
}

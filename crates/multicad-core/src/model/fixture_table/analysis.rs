//! Contacts and findings of placed fixtures against member footprints on
//! the table, and the solver objective measured from them. Geometry only:
//! a contact means a fixture surface lies within the contact tolerance of a
//! member outline in the table plane and reaches above the member's
//! underside. It says nothing about clamping force, distortion or safety.
use super::*;

/// Below this a separation counts as touching, not overlapping.
pub const TOUCH_MM: f64 = 1e-6;
/// Locating contacts the solver aims for on every member.
pub const CONTACTS_PER_MEMBER: usize = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Contact {
    pub part: EntityId,
    /// Clear gap to the member outline, 0 to the contact tolerance.
    pub gap_mm: f64,
    /// Unit direction from the member toward the fixture.
    pub direction: [f64; 2],
    /// Axial position of the contact from the member's first corner.
    pub station_mm: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct FixtureAnalysis {
    pub id: EntityId,
    pub outline: Outline,
    pub height_mm: f64,
    pub contacts: Vec<Contact>,
}
/// The solver objective, compared lexicographically in field order (see
/// [`Objective::better_than`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Objective {
    /// Σ over members of the locating contacts missing to reach
    /// [`CONTACTS_PER_MEMBER`]. 0 means every member is held twice.
    pub missing_contacts: usize,
    /// Per member: the distance between its outermost contacts divided by
    /// its length (0 with fewer than two contacts).
    pub spread: Vec<(EntityId, f64)>,
    /// Sum of the contact gaps left after spacers.
    pub total_gap_mm: f64,
    pub fixtures_used: usize,
}
impl Objective {
    pub fn total_spread(&self) -> f64 {
        self.spread.iter().map(|(_, s)| s).sum()
    }
    /// Fewer missing contacts, then more total spread, then less gap, then
    /// fewer fixtures.
    pub fn better_than(&self, other: &Self) -> bool {
        const EPS: f64 = 1e-9;
        if self.missing_contacts != other.missing_contacts {
            return self.missing_contacts < other.missing_contacts;
        }
        let (a, b) = (self.total_spread(), other.total_spread());
        if (a - b).abs() > EPS {
            return a > b;
        }
        if (self.total_gap_mm - other.total_gap_mm).abs() > EPS {
            return self.total_gap_mm < other.total_gap_mm;
        }
        self.fixtures_used < other.fixtures_used
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub fixtures: Vec<FixtureAnalysis>,
    /// Interferences and placements a fabricator should check.
    pub findings: Vec<String>,
    pub objective: Objective,
}

/// Face contacts of one outline of the given height with the members: the
/// gap to a member face is within the tolerance, the fixture reaches above
/// the member's underside, and it meets a face rather than only a corner.
pub fn outline_contacts(
    outline: &Outline,
    height_mm: f64,
    members: &[MemberFootprint],
    tolerance_mm: f64,
) -> Vec<Contact> {
    members
        .iter()
        .filter(|m| height_mm > m.z_mm[0] + TOUCH_MM)
        .filter_map(|m| {
            // No overlap anywhere, then a face within the tolerance.
            if separation(outline, &m.outline()).0 < -TOUCH_MM {
                return None;
            }
            let c = face_contact(&m.outline, outline, tolerance_mm, TOUCH_MM)?;
            Some(Contact {
                part: m.part,
                gap_mm: c.gap_mm,
                direction: c.normal,
                station_mm: m.station(c.at),
            })
        })
        .collect()
}
/// The objective of locating contacts per member.
pub fn objective(
    members: &[MemberFootprint],
    contacts: &[(EntityId, &Contact)],
    fixtures_used: usize,
) -> Objective {
    let mut missing = 0;
    let mut spread = vec![];
    let mut total_gap_mm = 0.;
    for m in members {
        let mut stations: Vec<f64> = vec![];
        let mut holders = BTreeSet::new();
        for (fixture, c) in contacts.iter().filter(|(_, c)| c.part == m.part) {
            holders.insert(*fixture);
            stations.push(c.station_mm);
            total_gap_mm += c.gap_mm;
        }
        missing += CONTACTS_PER_MEMBER.saturating_sub(holders.len());
        let s = if holders.len() >= 2 {
            let (lo, hi) = stations
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), s| {
                    (a.min(*s), b.max(*s))
                });
            (hi - lo) / m.length().max(1e-9)
        } else {
            0.
        };
        spread.push((m.part, s));
    }
    Objective {
        missing_contacts: missing,
        spread,
        total_gap_mm,
        fixtures_used,
    }
}

/// Outlines, contacts, findings and objective of a setup's fixtures.
pub fn analyze(
    table: &FixtureTable,
    setup: &FixtureSetup,
    members: &[MemberFootprint],
) -> Result<Analysis, DocumentError> {
    setup.validate_on(table)?;
    let tol = setup.contact_tolerance_mm;
    let size = table.size();
    let mut out = vec![];
    let mut findings = vec![];
    for f in &setup.fixtures {
        let kind = table
            .fixture(f.fixture)
            .ok_or_else(|| invalid("A fixture type is missing"))?;
        let outline = fixture_outline(table, kind, &f.position).map_err(invalid)?;
        let height_mm = f.height(kind);
        let mark = f.mark.trim();
        if outline.points().iter().any(|p| {
            p[0] < -TOUCH_MM
                || p[1] < -TOUCH_MM
                || p[0] > size[0] + TOUCH_MM
                || p[1] > size[1] + TOUCH_MM
        }) {
            findings.push(format!("{mark} reaches past the table edge"));
        }
        for m in members {
            let (gap, _) = separation(&outline, &m.outline());
            if gap < -TOUCH_MM && height_mm > m.z_mm[0] + TOUCH_MM {
                findings.push(format!("{mark} overlaps {} by {:.3} mm", m.name, -gap));
            }
        }
        let contacts = outline_contacts(&outline, height_mm, members, tol);
        if let Some(m) = f.member
            && !contacts.iter().any(|c| c.part == m)
        {
            let name = members
                .iter()
                .find(|x| x.part == m)
                .map_or("its member", |x| x.name.as_str());
            findings.push(format!("{mark} does not touch {name}"));
        }
        out.push(FixtureAnalysis {
            id: f.id,
            outline,
            height_mm,
            contacts,
        });
    }
    for i in 0..out.len() {
        for j in i + 1..out.len() {
            let (gap, _) = separation(&out[i].outline, &out[j].outline);
            if gap < -TOUCH_MM {
                findings.push(format!(
                    "{} and {} overlap by {:.3} mm",
                    setup.fixtures[i].mark.trim(),
                    setup.fixtures[j].mark.trim(),
                    -gap
                ));
            }
        }
    }
    // A spacer holds a member only when a peg or stop backs it.
    let mut located = vec![];
    for (i, f) in setup.fixtures.iter().enumerate() {
        let is_spacer = table
            .fixture(f.fixture)
            .is_some_and(|k| matches!(k.kind, FixtureKind::Spacer { .. }));
        if is_spacer {
            let backed = setup.fixtures.iter().enumerate().any(|(j, g)| {
                j != i
                    && table
                        .fixture(g.fixture)
                        .is_some_and(|k| !matches!(k.kind, FixtureKind::Spacer { .. }))
                    && separation(&out[i].outline, &out[j].outline).0 <= TOUCH_MM + tol
            });
            if !backed {
                findings.push(format!(
                    "Spacer {} has no peg or stop behind it",
                    f.mark.trim()
                ));
                continue;
            }
        }
        located.extend(out[i].contacts.iter().map(|c| (f.id, c)));
    }
    let objective = objective(members, &located, setup.fixtures.len());
    Ok(Analysis {
        fixtures: out,
        findings,
        objective,
    })
}

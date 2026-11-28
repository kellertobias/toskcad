//! The fixture auto-solver. The frame placement is authored and never
//! moved; the solver adds fixtures from the table inventory to the
//! fixtures already in the setup.
//!
//! Objective, lexicographic ([`Objective::better_than`]):
//! 1. hard constraints: pegs in real holes, a hole holds one peg, the
//!    inventory is not exceeded, nothing reaches past the table edge, and no
//!    fixture overlaps a member footprint or another fixture;
//! 2. minimize the locating contacts missing to give every member
//!    [`CONTACTS_PER_MEMBER`] (a contact is a fixture within the contact
//!    tolerance of a member outline, directly or through a spacer backed by
//!    a round peg);
//! 3. maximize the sum over members of contact spread (outermost contact
//!    distance divided by member length);
//! 4. minimize the total gap left;
//! 5. minimize the fixtures used.
//!
//! The search is greedy: each step adds the candidate (a peg, a stop, or a
//! round peg with a spacer) that most improves the objective, preferring a
//! first contact far from the member middle; ties go to inventory order,
//! then hole order. It is deterministic. It does not analyze clamping,
//! distortion, strength or safety.
use super::*;
use multicad_precision::PortableMath as _;

#[derive(Clone, Debug, PartialEq)]
pub struct SolveResult {
    /// The setup's existing fixtures followed by the ones added.
    pub fixtures: Vec<PlacedFixture>,
    pub added: usize,
    pub objective: Objective,
    pub findings: Vec<String>,
}
#[derive(Clone)]
struct Candidate {
    items: Vec<PlacedFixture>,
    outlines: Vec<Outline>,
    holes: Vec<[u32; 2]>,
    contacts: Vec<Contact>,
    order: (usize, [u32; 2], bool),
}
fn next_mark(used: &mut BTreeSet<String>) -> String {
    let mut n = used.len() + 1;
    loop {
        let mark = format!("F{n}");
        if used.insert(mark.clone()) {
            return mark;
        }
        n += 1;
    }
}
fn clear_of(
    outline: &Outline,
    height: f64,
    members: &[MemberFootprint],
    placed: &[Outline],
) -> bool {
    members
        .iter()
        .all(|m| height <= m.z_mm[0] + TOUCH_MM || separation(outline, &m.outline()).0 >= -TOUCH_MM)
        && placed.iter().all(|p| separation(outline, p).0 >= -TOUCH_MM)
}
fn on_table(outline: &Outline, size: [f64; 2]) -> bool {
    outline.points().iter().all(|p| {
        p[0] >= -TOUCH_MM
            && p[1] >= -TOUCH_MM
            && p[0] <= size[0] + TOUCH_MM
            && p[1] <= size[1] + TOUCH_MM
    })
}

/// Place fixtures for `setup` on `table` around `members` (footprints in
/// table coordinates). Existing fixtures stay; previously solver-placed
/// fixtures are replaced when `replace_solved`.
pub fn solve_fixtures(
    table: &FixtureTable,
    setup: &FixtureSetup,
    members: &[MemberFootprint],
    replace_solved: bool,
) -> Result<SolveResult, DocumentError> {
    let mut base = setup.clone();
    if replace_solved {
        base.fixtures.retain(|f| f.placed_by != PlacedBy::Solver);
    }
    let start = analyze(table, &base, members)?;
    let tol = setup.contact_tolerance_mm;
    let size = table.size();
    let g = &table.grid;
    let mut remaining: BTreeMap<EntityId, u32> =
        table.fixtures.iter().map(|f| (f.id, f.quantity)).collect();
    let mut holes: BTreeSet<[u32; 2]> = BTreeSet::new();
    for f in &base.fixtures {
        let kind = table
            .fixture(f.fixture)
            .ok_or_else(|| invalid("A fixture type is missing"))?;
        *remaining.entry(f.fixture).or_default() -= 1;
        holes.extend(occupied_holes(table, kind, &f.position).map_err(invalid)?);
    }
    let mut placed: Vec<Outline> = start.fixtures.iter().map(|f| f.outline.clone()).collect();
    let mut contacts: Vec<(EntityId, Contact)> = vec![];
    for (f, a) in base.fixtures.iter().zip(&start.fixtures) {
        contacts.extend(a.contacts.iter().map(|c| (f.id, c.clone())));
    }
    let mut marks: BTreeSet<String> = base
        .fixtures
        .iter()
        .map(|f| f.mark.trim().to_owned())
        .collect();
    let spacers: Vec<&FixtureType> = table
        .fixtures
        .iter()
        .filter(|f| matches!(f.kind, FixtureKind::Spacer { .. }))
        .collect();
    let max_spacer = spacers
        .iter()
        .map(|s| match s.kind {
            FixtureKind::Spacer { thickness_mm, .. } => thickness_mm,
            _ => 0.,
        })
        .fold(0., f64::max);
    let mut fixtures = base.fixtures.clone();
    let mut added = 0;
    loop {
        let current = objective(
            members,
            &contacts.iter().map(|(f, c)| (*f, c)).collect::<Vec<_>>(),
            fixtures.len(),
        );
        if current.missing_contacts == 0 {
            break;
        }
        let mut best: Option<(Candidate, Objective, f64)> = None;
        for (type_index, kind) in table.fixtures.iter().enumerate() {
            if remaining.get(&kind.id).copied().unwrap_or(0) == 0
                || matches!(kind.kind, FixtureKind::Spacer { .. })
            {
                continue;
            }
            let turns: &[bool] = match kind.kind {
                FixtureKind::RectangularPeg { holes: h, .. } if h[0] != h[1] => &[false, true],
                _ => &[false],
            };
            for &quarter_turn in turns {
                for i in 0..g.holes[0] {
                    for j in 0..g.holes[1] {
                        let position = FixturePosition::Hole {
                            hole: [i, j],
                            quarter_turn,
                        };
                        let Ok(span) = occupied_holes(table, kind, &position) else {
                            continue;
                        };
                        if span.iter().any(|h| holes.contains(h)) {
                            continue;
                        }
                        let Ok(outline) = fixture_outline(table, kind, &position) else {
                            continue;
                        };
                        if !on_table(&outline, size)
                            || !clear_of(&outline, kind.height_mm, members, &placed)
                        {
                            continue;
                        }
                        let item = PlacedFixture {
                            placed_by: PlacedBy::Solver,
                            ..PlacedFixture::new("", kind.id, position.clone())
                        };
                        let order = (type_index, [i, j], quarter_turn);
                        let direct = outline_contacts(&outline, kind.height_mm, members, tol);
                        let mut options = vec![];
                        if !direct.is_empty() {
                            options.push(Candidate {
                                items: vec![item.clone()],
                                outlines: vec![outline.clone()],
                                holes: span.clone(),
                                contacts: direct,
                                order,
                            });
                        }
                        // A round peg short of a member face by a spacer
                        // thickness: the spacer closes the gap.
                        if let (
                            FixtureKind::RoundPeg { outer_diameter_mm },
                            Outline::Circle { center, .. },
                        ) = (&kind.kind, &outline)
                        {
                            for m in members {
                                if kind.height_mm <= m.z_mm[0] + TOUCH_MM {
                                    continue;
                                }
                                let Some(face) =
                                    face_contact(&m.outline, &outline, max_spacer + tol, TOUCH_MM)
                                else {
                                    continue;
                                };
                                let (gap, dir) = (face.gap_mm, face.normal);
                                if gap <= tol {
                                    continue;
                                }
                                for spacer in &spacers {
                                    let FixtureKind::Spacer { thickness_mm, .. } = spacer.kind
                                    else {
                                        continue;
                                    };
                                    if remaining.get(&spacer.id).copied().unwrap_or(0) == 0
                                        || thickness_mm > gap + TOUCH_MM
                                        || gap - thickness_mm > tol
                                    {
                                        continue;
                                    }
                                    let r = outer_diameter_mm / 2.;
                                    let face = [
                                        center[0] - dir[0] * (r + gap),
                                        center[1] - dir[1] * (r + gap),
                                    ];
                                    let position = FixturePosition::Free {
                                        center_mm: [
                                            face[0] + dir[0] * thickness_mm / 2.,
                                            face[1] + dir[1] * thickness_mm / 2.,
                                        ],
                                        angle_deg: dir[1].portable_atan2(dir[0]).to_degrees(),
                                    };
                                    let Ok(block) = fixture_outline(table, spacer, &position)
                                    else {
                                        continue;
                                    };
                                    let mut others = placed.clone();
                                    others.push(outline.clone());
                                    let others_members: Vec<MemberFootprint> = members
                                        .iter()
                                        .filter(|x| x.part != m.part)
                                        .cloned()
                                        .collect();
                                    if !on_table(&block, size)
                                        || !clear_of(
                                            &block,
                                            spacer.height_mm,
                                            &others_members,
                                            &placed,
                                        )
                                        || separation(&block, &m.outline()).0 < -TOUCH_MM
                                    {
                                        continue;
                                    }
                                    let through =
                                        outline_contacts(&block, spacer.height_mm, members, tol);
                                    if !through.iter().any(|c| c.part == m.part) {
                                        continue;
                                    }
                                    options.push(Candidate {
                                        items: vec![
                                            item.clone(),
                                            PlacedFixture {
                                                placed_by: PlacedBy::Solver,
                                                ..PlacedFixture::new("", spacer.id, position)
                                            },
                                        ],
                                        outlines: vec![outline.clone(), block],
                                        holes: span.clone(),
                                        contacts: through,
                                        order,
                                    });
                                }
                            }
                        }
                        for c in options {
                            let mut trial: Vec<(EntityId, &Contact)> =
                                contacts.iter().map(|(f, c)| (*f, c)).collect();
                            let key = EntityId::nil();
                            trial.extend(c.contacts.iter().map(|x| (key, x)));
                            let o = objective(members, &trial, fixtures.len() + c.items.len());
                            if o.missing_contacts >= current.missing_contacts {
                                continue;
                            }
                            // A first contact on a member: prefer one far
                            // from its middle, so the second can spread.
                            let end_bias: f64 = c
                                .contacts
                                .iter()
                                .filter_map(|x| {
                                    let m = members.iter().find(|m| m.part == x.part)?;
                                    Some(
                                        (x.station_mm - m.length() / 2.).abs()
                                            / m.length().max(1e-9),
                                    )
                                })
                                .sum();
                            let better = match &best {
                                None => true,
                                Some((b, bo, bb)) => {
                                    if o.better_than(bo) {
                                        true
                                    } else if bo.better_than(&o) {
                                        false
                                    } else if (end_bias - bb).abs() > 1e-9 {
                                        end_bias > *bb
                                    } else {
                                        c.order < b.order
                                    }
                                }
                            };
                            if better {
                                best = Some((c, o, end_bias));
                            }
                        }
                    }
                }
            }
        }
        let Some((c, ..)) = best else {
            break;
        };
        holes.extend(c.holes.iter().copied());
        placed.extend(c.outlines.iter().cloned());
        let mut items = c.items;
        for item in &mut items {
            item.mark = next_mark(&mut marks);
            *remaining.entry(item.fixture).or_default() -= 1;
        }
        // The located member and the contacts belong to the last item: the
        // peg itself, or the spacer in front of it.
        let holder = items.last().map(|i| i.id).unwrap_or_default();
        if let Some(last) = items.last_mut() {
            last.member = c.contacts.first().map(|x| x.part);
        }
        if let [peg, spacer] = items.as_mut_slice() {
            peg.notes = format!("Backs spacer {}", spacer.mark);
        }
        contacts.extend(c.contacts.into_iter().map(|x| (holder, x)));
        added += items.len();
        fixtures.extend(items);
    }
    let solved = FixtureSetup {
        fixtures: fixtures.clone(),
        ..setup.clone()
    };
    let analysis = analyze(table, &solved, members)?;
    Ok(SolveResult {
        fixtures,
        added,
        objective: analysis.objective,
        findings: analysis.findings,
    })
}

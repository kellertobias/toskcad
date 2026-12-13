//! Static, small-displacement preview. Each part has three translations at
//! the center of its world-aligned bounding box. Loads act there. Links have
//! no slip and no rotation, but the stock between centers and joints flexes.
//! This spring model does not resolve local stress, contact or failure.
use std::collections::{BTreeMap, BTreeSet};

mod profiles;
pub use profiles::{Profile, solve_profiles};

#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub bounds_mm: [[f64; 3]; 2],
    pub elastic_modulus_mpa: f64,
    pub force_n: Option<[f64; 3]>,
    pub fixed: bool,
}

#[derive(Default)]
struct Node {
    members: Vec<usize>,
    links: Vec<(usize, usize)>,
    fixed: bool,
}

const RANGE: &str = "Deformation outside calculation range.";
const UNSUPPORTED: &str = "No path to a fixed support.";
const MAX_FREE_NODES: usize = 256;

/// Center displacement magnitude in mm for each input part. Members of a
/// one-part group share one translation. A bad load path affects only its
/// free component: independent branches meeting at a clamp can still solve.
pub fn solve(
    parts: &[Part],
    links: &[(usize, usize)],
    groups: &[Vec<usize>],
) -> Result<Vec<Result<f64, String>>, String> {
    Ok(solve_vectors(parts, links, groups)?
        .displacements
        .into_iter()
        .map(|vector| vector.and_then(magnitude))
        .collect())
}

fn magnitude(vector: [f64; 3]) -> Result<f64, String> {
    let mm = vector.iter().map(|x| x * x).sum::<f64>().sqrt();
    mm.is_finite().then_some(mm).ok_or_else(|| RANGE.into())
}

struct Solution {
    nodes: Vec<Node>,
    owner: Vec<usize>,
    displacements: Vec<Result<[f64; 3], String>>,
}

fn solve_vectors(
    parts: &[Part],
    links: &[(usize, usize)],
    groups: &[Vec<usize>],
) -> Result<Solution, String> {
    let n = parts.len();
    if n == 0 {
        return Err("Select parts for the deformation preview.".into());
    }
    let mut owner = vec![None; n];
    for group in groups {
        let &first = group.first().ok_or("Empty one-part group.")?;
        for &member in group {
            if member >= n || owner[member].replace(first).is_some() {
                return Err("Review missing or repeated one-part members.".into());
            }
        }
    }
    let owner: Vec<_> = owner
        .into_iter()
        .enumerate()
        .map(|(i, id)| id.unwrap_or(i))
        .collect();
    let mut nodes: Vec<_> = (0..n).map(|_| Node::default()).collect();
    for (i, part) in parts.iter().enumerate() {
        let node = &mut nodes[owner[i]];
        node.fixed |= part.fixed;
        node.members.push(i);
    }
    let mut distinct = BTreeSet::new();
    for &(a, b) in links {
        if a >= n || b >= n || a == b {
            return Err("A rigid connection needs two different parts.".into());
        }
        if owner[a] != owner[b] && distinct.insert((a.min(b), a.max(b))) {
            nodes[owner[a]].links.push((a, b));
            nodes[owner[b]].links.push((b, a));
        }
    }

    let mut displacements = vec![Ok([0.; 3]); n];
    let mut seen = vec![false; n];
    for (id, node) in nodes.iter().enumerate() {
        if seen[id] || node.members.is_empty() || node.fixed {
            continue;
        }
        let mut pending = vec![id];
        seen[id] = true;
        let mut component = Vec::new();
        let mut supported = false;
        while let Some(i) = pending.pop() {
            component.push(i);
            for &(_, b) in &nodes[i].links {
                let j = owner[b];
                if nodes[j].fixed {
                    supported = true;
                } else if !seen[j] {
                    seen[j] = true;
                    pending.push(j);
                }
            }
        }
        let solution = if !supported {
            Err(UNSUPPORTED)
        } else if component.len() > MAX_FREE_NODES {
            Err("Limit a connected branch to 256 free parts or groups.")
        } else {
            solve_component(parts, &nodes, &owner, &component)
        };
        for (i, id) in component.into_iter().enumerate() {
            for &member in &nodes[id].members {
                displacements[member] = solution
                    .as_ref()
                    .map(|values| values[i])
                    .map_err(|s| (*s).into());
            }
        }
    }
    Ok(Solution {
        nodes,
        owner,
        displacements,
    })
}

/// Compliance (mm/N) from the center to the estimated joint. Use the
/// midpoint of overlapping bounds, or the nearest face across a gap. For
/// each orthogonal portion of that path add axial L/EA and transverse
/// L³/(12EI) compliance, with I = area × bending depth² / 12.
fn compliance(part: &Part, other: &Part) -> Result<[f64; 3], &'static str> {
    let [lo, hi] = part.bounds_mm;
    let [start, end] = other.bounds_mm;
    let size: [f64; 3] = std::array::from_fn(|i| hi[i] - lo[i]);
    let mut c = [0.; 3];
    for i in 0..3 {
        if !size[i].is_finite()
            || size[i] <= 0.
            || !start[i].is_finite()
            || !end[i].is_finite()
            || start[i] >= end[i]
        {
            return Err("Check solid part bounds.");
        }
        let joint = lo[i]
            .max(start[i])
            .midpoint(hi[i].min(end[i]))
            .clamp(lo[i], hi[i]);
        let length = (joint - lo[i].midpoint(hi[i])).abs();
        if length == 0. {
            continue;
        }
        let area = size[(i + 1) % 3] * size[(i + 2) % 3];
        let axial = length / (part.elastic_modulus_mpa * area);
        for (axis, value) in c.iter_mut().enumerate() {
            *value += if i == axis {
                axial
            } else {
                axial * (length / size[axis]).powi(2)
            };
        }
    }
    Ok(c)
}

fn solve_component(
    parts: &[Part],
    nodes: &[Node],
    owner: &[usize],
    component: &[usize],
) -> Result<Vec<[f64; 3]>, &'static str> {
    let count = component.len();
    let local: BTreeMap<_, _> = component
        .iter()
        .enumerate()
        .map(|(i, &id)| (id, i))
        .collect();
    let mut loads = vec![[0.; 3]; count];
    let mut stiffness = vec![vec![[0.; 3]; count]; count];
    for (i, &id) in component.iter().enumerate() {
        for &member in &nodes[id].members {
            let part = &parts[member];
            if !part.elastic_modulus_mpa.is_finite() || part.elastic_modulus_mpa <= 0. {
                return Err("Set a positive elastic modulus.");
            }
            let force = part
                .force_n
                .filter(|v| v.iter().all(|n| n.is_finite()))
                .ok_or("Missing load data.")?;
            for (total, f) in loads[i].iter_mut().zip(force) {
                *total += f;
            }
        }
    }
    for (i, &id) in component.iter().enumerate() {
        for &(a, b) in &nodes[id].links {
            // The diagonal is stiffness to ground. A fixed support adds no
            // compliance. Each free-to-free link is assembled only once.
            let j = local.get(&owner[b]).copied().unwrap_or(i);
            if j < i {
                continue;
            }
            let left = compliance(&parts[a], &parts[b])?;
            let right = if j == i {
                [0.; 3]
            } else {
                compliance(&parts[b], &parts[a])?
            };
            for axis in 0..3 {
                let flex = left[axis] + right[axis];
                if flex == 0. {
                    return Err("Cannot locate the joint from these bounds.");
                }
                let k = flex.recip();
                if !k.is_finite() || k <= 0. {
                    return Err(RANGE);
                }
                stiffness[i][j][axis] += k;
            }
        }
    }
    for axis in 0..3 {
        equilibrium(&mut stiffness, &mut loads, axis)?;
    }
    if !loads.iter().flatten().all(|v| v.is_finite()) {
        return Err(RANGE);
    }
    Ok(loads)
}

/// Eliminate a spring junction by distributing its load and stiffness
/// over the remaining neighbors in proportion to each incident stiffness.
/// This keeps stiffness sums nonnegative even next to much softer members.
fn equilibrium(
    springs: &mut [Vec<[f64; 3]>],
    loads: &mut [[f64; 3]],
    axis: usize,
) -> Result<(), &'static str> {
    for i in 0..springs.len() {
        let (done, rest) = springs.split_at_mut(i + 1);
        let row = &mut done[i];
        let sum: f64 = row[i..].iter().map(|s| s[axis]).sum();
        if !sum.is_finite() || sum <= 0. {
            return Err(RANGE);
        }
        let load = loads[i][axis];
        for (j, next) in (i + 1..).zip(rest) {
            if row[j][axis] == 0. {
                continue;
            }
            let share = row[j][axis] / sum;
            loads[j][axis] += share * load;
            next[j][axis] += share * row[i][axis];
            for (edge, via) in next[j + 1..].iter_mut().zip(&row[j + 1..]) {
                edge[axis] += share * via[axis];
            }
            row[j][axis] = share;
        }
        loads[i][axis] /= sum;
    }
    for (i, row) in springs.iter().enumerate().rev() {
        let correction = row[i + 1..]
            .iter()
            .zip(&loads[i + 1..])
            .map(|(edge, u)| edge[axis] * u[axis])
            .sum::<f64>();
        loads[i][axis] += correction;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(from: f64, to: f64, force: f64) -> Part {
        Part {
            bounds_mm: [[from, 0., 0.], [to, 10., 10.]],
            elastic_modulus_mpa: 1000.,
            force_n: Some([force, 0., 0.]),
            fixed: false,
        }
    }

    fn clamp() -> Part {
        Part {
            fixed: true,
            elastic_modulus_mpa: 0.,
            force_n: None,
            ..bar(-10., 0., 0.)
        }
    }

    fn near(value: &Result<f64, String>, expected: f64) {
        assert!(
            (value.as_ref().unwrap() - expected).abs() < 1e-10,
            "{value:?} vs {expected}"
        );
    }

    #[test]
    fn shelf_matches_fixed_end_midpoint_bending_and_respects_the_load_axis() {
        let shelf = Part {
            bounds_mm: [[0.; 3], [1000., 200., 20.]],
            elastic_modulus_mpa: 10_000.,
            force_n: Some([0., 0., -100.]),
            fixed: false,
        };
        let support = |min, max| Part {
            bounds_mm: [[min, 0., 0.], [max, 200., 20.]],
            ..clamp()
        };
        let mut parts = [support(-20., 0.), shelf, support(1000., 1020.)];
        let links = [(0, 1), (1, 2)];
        let down = solve(&parts, &links, &[]).unwrap();
        let inertia = 200. * 20_f64.powi(3) / 12.;
        let expected = 100. * 1000_f64.powi(3) / (192. * 10_000. * inertia);
        near(&down[1], expected);
        parts[1].force_n = Some([0., 100., 0.]);
        near(&solve(&parts, &links, &[]).unwrap()[1], expected / 100.);
        parts[1].elastic_modulus_mpa *= 2.;
        near(&solve(&parts, &links, &[]).unwrap()[1], expected / 200.);
    }

    #[test]
    fn axial_chain_transfers_load_but_only_one_part_groups_share_displacement() {
        let parts = [clamp(), bar(0., 100., 0.), bar(100., 200., 100.)];
        let links = [(1, 0), (2, 1), (1, 2)];
        let separate = solve(&parts, &links, &[]).unwrap();
        near(&separate[0], 0.);
        // F L / EA at the two centers, with the point force at x = 150.
        near(&separate[1], 0.05);
        near(&separate[2], 0.15);
        let joined = solve(&parts, &links, &[vec![2, 1]]).unwrap();
        near(&joined[1], 0.05);
        assert_eq!(joined[1], joined[2]);
        let held = solve(&parts, &links, &[vec![0, 1, 2]]).unwrap();
        assert_eq!(held, vec![Ok(0.); 3]);
    }

    #[test]
    fn a_center_load_splits_between_equal_axial_paths() {
        let parts = [
            bar(100., 200., -200.),
            bar(0., 100., 0.),
            bar(200., 300., 0.),
            clamp(),
            Part {
                bounds_mm: [[300., 0., 0.], [310., 10., 10.]],
                ..clamp()
            },
        ];
        let values = solve(&parts, &[(0, 1), (0, 2), (1, 3), (2, 4)], &[]).unwrap();
        near(&values[0], 0.15);
        near(&values[1], 0.05);
        near(&values[2], 0.05);
    }

    #[test]
    fn incomplete_branches_and_floating_parts_never_publish_false_zeroes() {
        let part = bar(0., 100., 100.);
        let parts = [
            clamp(),
            part,
            Part {
                force_n: None,
                ..part
            },
            Part {
                elastic_modulus_mpa: 0.,
                ..part
            },
            bar(100., 200., 5.),
            part,
        ];
        let results = solve(&parts, &[(0, 1), (0, 2), (0, 3), (4, 2)], &[]).unwrap();
        near(&results[1], 0.05);
        assert_eq!(results[2], results[4]);
        assert!(results[2].as_ref().unwrap_err().contains("load"));
        assert!(results[3].as_ref().unwrap_err().contains("modulus"));
        assert_eq!(results[5], Err(UNSUPPORTED.into()));
        assert!(solve(&parts, &[(0, 99)], &[]).is_err());
        assert!(solve(&parts, &[(0, 0)], &[]).is_err());
        assert!(solve(&parts, &[], &[vec![1, 2], vec![2, 3]]).is_err());
        assert!(solve(&[clamp(), bar(0., f64::NAN, 1.)], &[(0, 1)], &[]).unwrap()[1].is_err());
    }
}

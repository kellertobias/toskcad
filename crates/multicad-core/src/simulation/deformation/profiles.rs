//! Euler–Bernoulli span recovery from the spring network. This refines local
//! deflection, not the network reactions. No torsion or joint rotation.
use super::{Node, Part, RANGE, Solution, magnitude, solve_vectors};

const INTERVALS: usize = 32;

/// Displacement magnitudes at equally spaced world coordinates along one
/// axis. A single sample denotes a constant translation across the part.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    /// A rigid payload follows its support. Its translation is not a
    /// displacement field for deformation of the payload itself.
    pub payload: bool,
    pub axis: usize,
    pub min_mm: f64,
    pub max_mm: f64,
    pub samples_mm: Vec<f64>,
}

fn profile(part: &Part, axis: usize, samples_mm: Vec<f64>) -> Profile {
    Profile {
        payload: false,
        axis,
        min_mm: part.bounds_mm[0][axis],
        max_mm: part.bounds_mm[1][axis],
        samples_mm,
    }
}

/// A slender member attached by its opposing end faces can bend between
/// translated, rotation-restrained supports. A single fixed end gives a
/// cantilever. Other parts retain the original center estimate.
pub fn solve_profiles(
    parts: &[Part],
    links: &[(usize, usize)],
    groups: &[Vec<usize>],
) -> Result<Vec<Result<Profile, String>>, String> {
    let solution = solve_vectors(parts, links, groups)?;
    let mut profiles: Vec<_> = solution
        .displacements
        .iter()
        .zip(parts)
        .map(|(value, part)| {
            value
                .clone()
                .and_then(magnitude)
                .map(|mm| profile(part, 0, vec![mm]))
        })
        .collect();
    for (id, node) in solution.nodes.iter().enumerate() {
        if node.fixed || profiles[id].is_err() || !(1..=2).contains(&node.links.len()) {
            continue;
        }
        let Some(span) = Span::identify(parts, node, &solution) else {
            continue;
        };
        if let Err(message) = span.recover(parts, node, &mut profiles) {
            for &member in &node.members {
                profiles[member] = Err(message.clone());
            }
        }
    }
    Ok(profiles)
}

// Removing the span must leave each support a path to ground. A pendant
// load or an unsupported extension must not be mistaken for a second clamp.
fn grounded_without_beam(solution: &Solution, start: usize, beam: usize) -> bool {
    let mut seen = std::collections::BTreeSet::from([beam, start]);
    let mut pending = vec![start];
    while let Some(node) = pending.pop() {
        for &(_, other) in &solution.nodes[node].links {
            let neighbor = solution.owner[other];
            if solution.nodes[neighbor].fixed {
                return true;
            }
            if seen.insert(neighbor) {
                pending.push(neighbor);
            }
        }
    }
    false
}

struct Span {
    beam: usize,
    axis: usize,
    size: [f64; 3],
    start: [f64; 3],
    end: Option<[f64; 3]>,
    reversed: bool,
}

impl Span {
    fn identify(parts: &[Part], node: &Node, solution: &Solution) -> Option<Self> {
        let beam = node.links[0].0;
        let [lo, hi] = parts[beam].bounds_mm;
        let size: [f64; 3] = std::array::from_fn(|i| hi[i] - lo[i]);
        let mut axes = [0, 1, 2];
        axes.sort_by(|&a, &b| size[a].total_cmp(&size[b]));
        let [depth, width, axis] = axes;
        // A broad plate or a short block has no clear beam span.
        if size[axis] < 2. * size[width] || size[axis] < 8. * size[depth] {
            return None;
        }
        let mut ends = [None; 2];
        for &(member, support) in &node.links {
            if member != beam {
                return None;
            }
            let [from, to] = parts[support].bounds_mm;
            if [depth, width]
                .into_iter()
                .any(|i| hi[i].min(to[i]) <= lo[i].max(from[i]))
            {
                return None;
            }
            let side = if (lo[axis] - to[axis]).abs() <= 1e-5 {
                0
            } else if (hi[axis] - from[axis]).abs() <= 1e-5 {
                1
            } else {
                return None;
            };
            let owner = solution.owner[support];
            if !solution.nodes[owner].fixed
                && (node.links.len() == 1
                    || !grounded_without_beam(solution, owner, solution.owner[beam]))
            {
                return None;
            }
            if ends[side]
                .replace(*solution.displacements[support].as_ref().ok()?)
                .is_some()
            {
                return None;
            }
        }
        let reversed = ends[0].is_none();
        Some(Self {
            beam,
            axis,
            size,
            start: ends[0].or(ends[1])?,
            end: if reversed { None } else { ends[1] },
            reversed,
        })
    }

    fn recover(
        &self,
        parts: &[Part],
        node: &Node,
        profiles: &mut [Result<Profile, String>],
    ) -> Result<(), String> {
        let beam = &parts[self.beam];
        let axis = self.axis;
        let length = self.size[axis];
        let origin = beam.bounds_mm[0][axis];
        // The beam's own resultant is distributed over L. A payload's
        // force enters through its actual center, without cover stiffness.
        let mut loads = Vec::new();
        for &member in &node.members {
            if member == self.beam {
                continue;
            }
            let [lo, hi] = parts[member].bounds_mm;
            if !(0..3).all(|i| lo[i].is_finite() && hi[i].is_finite() && lo[i] < hi[i]) {
                return Err("Check solid part bounds.".into());
            }
            let a = (lo[axis].midpoint(hi[axis]) - origin) / length;
            if !(0. ..=1.).contains(&a) {
                // A group spanning multiple parts is not a localized payload.
                return Ok(());
            }
            loads.push((
                member,
                a,
                parts[member].force_n.ok_or("Missing load data.")?,
            ));
        }
        let uniform = beam.force_n.ok_or("Missing load data.")?;
        let area = self.size[(axis + 1) % 3] * self.size[(axis + 2) % 3];
        let axial = length / (beam.elastic_modulus_mpa * area);
        let flexibility: [f64; 3] = std::array::from_fn(|i| {
            if i == axis {
                axial
            } else {
                12. * axial * (length / self.size[i]).powi(2)
            }
        });
        if !flexibility.iter().all(|k| k.is_finite() && *k > 0.) {
            return Err(RANGE.into());
        }
        let orient = |t: f64| if self.reversed { 1. - t } else { t };
        let fixed_ends = self.end.is_some();
        let displacement = |t: f64| {
            let x = orient(t);
            std::array::from_fn(|i| {
                let axial = i == axis;
                // Zero end rotations give the cubic Hermite displacement
                // interpolant. Axial support displacement is linear.
                let h = if axial { x } else { x * x * (3. - 2. * x) };
                let base = self
                    .end
                    .map_or(self.start[i], |end| (1. - h) * self.start[i] + h * end[i]);
                let mut force = uniform[i] * uniform_factor(x, fixed_ends, axial);
                for &(_, a, f) in &loads {
                    force += f[i] * point_factor(x, orient(a), fixed_ends, axial);
                }
                base + flexibility[i] * force
            })
        };
        let samples = (0..=INTERVALS)
            .map(|i| displacement(i as f64 / INTERVALS as f64))
            .collect::<Vec<_>>();
        let mm = samples
            .iter()
            .copied()
            .map(magnitude)
            .collect::<Result<Vec<_>, _>>()?;
        profiles[self.beam] = Ok(profile(beam, axis, mm));
        for &(member, a, _) in &loads {
            // Interpolate signed vectors before taking the norm. This keeps
            // large groups linear in size and follows the displayed curve.
            let position = a * INTERVALS as f64;
            let left = (position as usize).min(INTERVALS - 1);
            let f = position - left as f64;
            let v = std::array::from_fn(|i| samples[left][i] * (1. - f) + samples[left + 1][i] * f);
            profiles[member] = Ok(Profile {
                payload: true,
                ..profile(&parts[member], axis, vec![magnitude(v)?])
            });
        }
        Ok(())
    }
}

// Dimensionless coordinates x and a in [0,1]. Multiply by total force and
// L³/EI for bending, L/EA for axial translation. See Fundamentals of Machine
// Component Design, appendix D, cantilever and fixed-end deflection tables.
fn uniform_factor(x: f64, fixed_ends: bool, axial: bool) -> f64 {
    match (fixed_ends, axial) {
        (true, false) => (x * (1. - x)).powi(2) / 24.,
        (false, false) => x * x * (x * x - 4. * x + 6.) / 24.,
        (true, true) => x * (1. - x) / 2.,
        (false, true) => x * (2. - x) / 2.,
    }
}

fn point_factor(x: f64, a: f64, fixed_ends: bool, axial: bool) -> f64 {
    let (u, v) = (x.min(a), x.max(a));
    match (fixed_ends, axial) {
        (true, false) => (u * (1. - v)).powi(2) * (3. * v - (1. + 2. * v) * u) / 6.,
        (false, false) => u * u * (3. * v - u) / 6.,
        (true, true) => u * (1. - v),
        (false, true) => u,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const E: f64 = 10_000.;
    const L: f64 = 1000.;
    const I: f64 = 200. * 8000. / 12.;

    fn block(x1: f64, x2: f64, downward: f64) -> Part {
        Part {
            bounds_mm: [[x1, 0., 0.], [x2, 200., 20.]],
            elastic_modulus_mpa: E,
            force_n: Some([0., 0., -downward]),
            fixed: false,
        }
    }

    fn clamp(x: f64) -> Part {
        Part {
            fixed: true,
            ..block(x, x + 20., 0.)
        }
    }

    fn book(x: f64, load: f64) -> Part {
        Part {
            bounds_mm: [[x - 20., 10., 20.], [x + 20., 190., 240.]],
            ..block(0., 1., load)
        }
    }

    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-10, "{actual} vs {expected}");
    }

    #[test]
    fn fixed_shelf_combines_distributed_weight_and_off_center_book_loads() {
        let parts = [
            clamp(-20.),
            block(0., L, 100.),
            clamp(L),
            book(250., 80.),
            book(500., 0.),
            book(750., 0.),
        ];
        let profiles = solve_profiles(&parts, &[(1, 2), (0, 1)], &[vec![4, 1, 5, 3]]).unwrap();
        let shelf = profiles[1].as_ref().unwrap();
        assert!(!shelf.payload);
        assert_eq!((shelf.axis, shelf.min_mm, shelf.max_mm), (0, 0., L));
        let y = &shelf.samples_mm;
        assert_eq!(y.len(), 33);
        assert_eq!((y[0], y[32]), (0., 0.));
        let factor = L.powi(3) / (E * I);
        // Under a point force at a: P a³ (L−a)³ / (3 EI L³).
        let a = 0.25_f64;
        close(
            y[8],
            factor * (100. * (a * (1. - a)).powi(2) / 24. + 80. * (a * (1. - a)).powi(3) / 3.),
        );
        close(
            y[16],
            factor * (100. / 384. + 80. * a * a * (3. - 4. * a) / 48.),
        );
        assert!(y[16] > y[8] && y[8] > y[24]);
        for (index, sample) in [(3, 8), (4, 16), (5, 24)] {
            assert!(profiles[index].as_ref().unwrap().payload);
            assert_eq!(profiles[index].as_ref().unwrap().samples_mm, [y[sample]]);
        }
        let unloaded = solve_profiles(&parts[..3], &[(1, 2), (0, 1)], &[]).unwrap();
        close(
            unloaded[1].as_ref().unwrap().samples_mm[16],
            factor * 100. / 384.,
        );
    }

    #[test]
    fn opposed_upright_motion_cancels_at_midspan_before_taking_magnitude() {
        let base = Part {
            bounds_mm: [[-20., 0., -220.], [L + 20., 200., -200.]],
            ..clamp(0.)
        };
        let upright = |x, force| Part {
            bounds_mm: [[x, 0., -200.], [x + 20., 200., 220.]],
            ..block(0., 1., force)
        };
        let parts = [
            base,
            upright(-20., 100.),
            block(0., L, 0.),
            upright(L, -100.),
        ];
        let links = [(0, 1), (1, 2), (2, 3), (3, 0)];
        let profiles = solve_profiles(&parts, &links, &[]).unwrap();
        let y = &profiles[2].as_ref().unwrap().samples_mm;
        assert_eq!(y.len(), 33);
        assert!(y[0] > 0.);
        close(y[0], profiles[1].as_ref().unwrap().samples_mm[0]);
        close(y[32], profiles[3].as_ref().unwrap().samples_mm[0]);
        close(y[16], 0.);
    }

    #[test]
    fn cantilever_on_positive_y_end_deflects_most_at_the_free_end() {
        let mut parts = [block(0., L, 60.), clamp(L), book(250., 30.)];
        for part in &mut parts {
            for p in &mut part.bounds_mm {
                p.swap(0, 1);
            }
        }
        let profiles = solve_profiles(&parts, &[(0, 1)], &[vec![0, 2]]).unwrap();
        let beam = profiles[0].as_ref().unwrap();
        assert_eq!(beam.axis, 1);
        let y = &beam.samples_mm;
        let a = 750_f64;
        close(
            y[0],
            60. * L.powi(3) / (8. * E * I) + 30. * a * a * (3. * L - a) / (6. * E * I),
        );
        close(y[32], 0.);
        assert!(y.windows(2).all(|p| p[0] > p[1]));
        close(profiles[2].as_ref().unwrap().samples_mm[0], y[8]);
    }

    #[test]
    fn ambiguous_load_path_falls_back_and_missing_loads_remain_unavailable() {
        let mut parts = [
            clamp(-20.),
            block(0., L, 60.),
            block(L, L + 20., 30.),
            block(L + 20., L + 40., 1.),
        ];
        let links = [(0, 1), (1, 2), (2, 3)];
        let profiles = solve_profiles(&parts, &links, &[]).unwrap();
        let scalar = super::super::solve(&parts, &links, &[]).unwrap();
        assert_eq!(
            profiles[1].as_ref().unwrap().samples_mm,
            [*scalar[1].as_ref().unwrap()]
        );
        parts[2].force_n = None;
        let invalid = solve_profiles(&parts, &links, &[]).unwrap();
        assert!(invalid[1].as_ref().unwrap_err().contains("load"));
        assert_eq!(invalid[0].as_ref().unwrap().samples_mm, [0.]);
    }
}

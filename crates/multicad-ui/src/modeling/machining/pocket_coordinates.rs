use super::drill_coordinates::number;
use multicad_precision::PortableMath as _;

const POSITION_TOLERANCE_MM: f64 = 1e-6;

#[derive(Default)]
pub(super) struct PocketCoordinates {
    pub(super) points: Vec<[f64; 2]>,
    pub(super) angle_deg: Option<f64>,
    pub(super) depth_mm: Option<f64>,
    pub(super) radius_mm: Option<f64>,
}

pub(super) struct PocketPlacement {
    pub(super) center: [f64; 2],
    pub(super) size: Option<[f64; 2]>,
    pub(super) angle_deg: Option<f64>,
}

impl PocketCoordinates {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let mut input = Self::default();
        for row in text
            .split([',', '\n'])
            .map(str::trim)
            .filter(|row| !row.is_empty())
        {
            let mut point = [None, None];
            let standalone_angle = input.points.len() == 2 && !row.contains(';');
            for value in row.split(';').map(str::trim) {
                let mut chars = value.chars();
                let first = chars.next()?.to_ascii_uppercase();
                let (slot, value) = match first {
                    'X' => (&mut point[0], chars.as_str()),
                    'Y' => (&mut point[1], chars.as_str()),
                    'Z' => (&mut input.depth_mm, chars.as_str()),
                    'R' => (&mut input.radius_mm, chars.as_str()),
                    'A' => (&mut input.angle_deg, chars.as_str().trim_end_matches('°')),
                    _ if value.ends_with('°') => {
                        (&mut input.angle_deg, value.trim_end_matches('°'))
                    }
                    _ if standalone_angle => (&mut input.angle_deg, value),
                    _ => (
                        point
                            .iter_mut()
                            .find(|coordinate| coordinate.is_none())
                            .unwrap_or(&mut input.angle_deg),
                        value,
                    ),
                };
                if slot.replace(number(value)?).is_some() {
                    return None;
                }
            }
            match point {
                [Some(x), Some(y)] => input.points.push([x, y]),
                [None, None] => (),
                _ => return None,
            }
        }
        if !(1..=3).contains(&input.points.len())
            || (input.points.len() == 3 && input.angle_deg.is_some())
            || input.depth_mm.is_some_and(|depth| depth <= 0.)
            || input.radius_mm.is_some_and(|radius| radius < 0.)
        {
            return None;
        }
        Some(input)
    }

    pub(super) fn placement(
        &self,
        face_point: impl Fn([f64; 2]) -> [f64; 2],
    ) -> Option<PocketPlacement> {
        let points: Vec<_> = self.points.iter().copied().map(face_point).collect();
        match points.as_slice() {
            [center] => Some(PocketPlacement {
                center: *center,
                size: None,
                angle_deg: self.angle_deg,
            }),
            [start, end] => {
                let angle_deg = self.angle_deg.unwrap_or(0.);
                let (sin, cos) = angle_deg.rem_euclid(360.).to_radians().portable_sin_cos();
                let [du, dv] = difference(*end, *start);
                let size = [(du * cos + dv * sin).abs(), (-du * sin + dv * cos).abs()];
                valid_size(size).then_some(PocketPlacement {
                    center: std::array::from_fn(|i| (start[i] + end[i]) * 0.5),
                    size: Some(size),
                    angle_deg: Some(angle_deg),
                })
            }
            [a, b, c] => corner_placement(*a, *b, *c),
            _ => None,
        }
    }
}

fn difference(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn valid_size(size: [f64; 2]) -> bool {
    size.into_iter()
        .all(|span| span.is_finite() && span > POSITION_TOLERANCE_MM)
}

fn corner_placement(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<PocketPlacement> {
    let rectangle = |a, b, c, require_corner| {
        let [du, dv] = difference(b, a);
        let length = du.portable_hypot(dv);
        if length <= POSITION_TOLERANCE_MM {
            return None;
        }
        let along = [du / length, dv / length];
        let across = [-along[1], along[0]];
        let delta = difference(c, a);
        let projection = delta[0] * along[0] + delta[1] * along[1];
        let height = delta[0] * across[0] + delta[1] * across[1];
        let size = [length, height.abs()];
        let tolerance = POSITION_TOLERANCE_MM;
        if !valid_size(size)
            || projection < -tolerance
            || projection > length + tolerance
            || (require_corner
                && projection.abs() > tolerance
                && (projection - length).abs() > tolerance)
        {
            return None;
        }
        Some(PocketPlacement {
            center: std::array::from_fn(|i| (a[i] + b[i] + across[i] * height) * 0.5),
            size: Some(size),
            angle_deg: Some(dv.portable_atan2(du).to_degrees()),
        })
    };
    // Three rectangular corners may be supplied in any order. Otherwise
    // the first two points form a side and the third lies on its opposite.
    rectangle(a, b, c, true)
        .or_else(|| rectangle(b, c, a, true))
        .or_else(|| rectangle(c, a, b, true))
        .or_else(|| rectangle(a, b, c, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pocket_options_and_turned_diagonal_keep_the_entered_corners() {
        let words = PocketCoordinates::parse("X100;Y100, 180;180;A30°;Z5;R2").unwrap();
        let other = PocketCoordinates::parse("100;100, 180;180, 30").unwrap();
        assert_eq!(other.angle_deg, words.angle_deg);
        assert_eq!((words.radius_mm, words.depth_mm), (Some(2.), Some(5.)));
        let result = words.placement(|point| point).unwrap();
        let [length, width] = result.size.unwrap();
        let (sin, cos) = 30_f64.to_radians().portable_sin_cos();
        let diagonal = [cos * length - sin * width, sin * length + cos * width];
        assert!(diagonal.into_iter().all(|axis| (axis - 80.).abs() < 1e-9));
        assert_eq!(result.center, [140., 140.]);
        assert_eq!(result.angle_deg, Some(30.));
    }

    #[test]
    fn pocket_three_points_are_corners_or_an_opposite_edge_reference() {
        for entry in [
            "100;100, 160;100, 160;150",
            "100;100, 160;150, 160;100",
            "100;100, 160;100, 135;150",
        ] {
            let placement = PocketCoordinates::parse(entry)
                .unwrap()
                .placement(|point| point)
                .unwrap();
            assert_eq!(placement.center, [130., 125.]);
            let [a, b] = placement.size.unwrap();
            assert_eq!([a.min(b), a.max(b)], [50., 60.]);
        }
        for invalid in [
            "100;100;Z0",
            "100;100;R-2",
            "1;2, 1;2, 1;3;A30",
            "10;10;A30;A50",
        ] {
            assert!(PocketCoordinates::parse(invalid).is_none());
        }
        let collinear = PocketCoordinates::parse("10;10, 20;20, 30;30").unwrap();
        assert!(collinear.placement(|point| point).is_none());
    }
}

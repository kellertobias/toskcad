use super::Corner;
use multicad_core::model::{PanelAxis, PanelEdgeName};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum GrooveMode {
    #[default]
    FaceDimensions,
    EdgeOffset,
    Points,
}

pub(super) struct GroovePlacement {
    pub(super) mode: GrooveMode,
    pub(super) edge: PanelEdgeName,
    pub(super) points: Option<[[f64; 2]; 2]>,
    pub(super) first_point: Option<[f64; 2]>,
    pub(super) edge_extent: Option<EdgeExtent>,
}

impl Default for GroovePlacement {
    fn default() -> Self {
        Self {
            mode: GrooveMode::FaceDimensions,
            edge: PanelEdgeName::VStart,
            points: None,
            first_point: None,
            edge_extent: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct EdgeExtent {
    offset: f64,
    ends: [f64; 2],
    corner: Corner,
}

impl EdgeExtent {
    pub(super) fn points(self, edge: PanelEdgeName, size: [f64; 2], width: f64) -> [[f64; 2]; 2] {
        let (along, from_far_edge) = match edge {
            PanelEdgeName::UStart => (1, false),
            PanelEdgeName::UEnd => (1, true),
            PanelEdgeName::VStart => (0, false),
            PanelEdgeName::VEnd => (0, true),
        };
        let across = 1 - along;
        let offset = self.offset + width / 2.;
        self.ends.map(|end| {
            let mut relative = [0.; 2];
            relative[along] = end;
            let mut point = self.corner.to_face(relative, size);
            point[across] = if from_far_edge {
                size[across] - offset
            } else {
                offset
            };
            point
        })
    }
}

pub(super) enum Location {
    Edge(EdgeExtent),
    Points([[f64; 2]; 2]),
}

pub(super) struct GrooveInput {
    pub(super) location: Location,
    pub(super) width: Option<f64>,
    pub(super) depth: Option<f64>,
}

#[derive(Clone, Copy)]
enum Field {
    X,
    Y,
    Offset,
    Start,
    End,
    Length,
    Width,
    Depth,
}

impl Field {
    fn from_letter(letter: char) -> Option<Self> {
        Some(match letter.to_ascii_uppercase() {
            'X' => Self::X,
            'Y' => Self::Y,
            'O' => Self::Offset,
            'S' => Self::Start,
            'E' => Self::End,
            'L' => Self::Length,
            'W' => Self::Width,
            'Z' => Self::Depth,
            _ => return None,
        })
    }
}

#[derive(Default)]
struct Fields([Option<f64>; 8]);

impl Fields {
    fn parse(text: &str, bare_fields: &[Field]) -> Option<Self> {
        let mut fields = Self::default();
        let mut bare = bare_fields.iter().copied();
        for token in text.split(';').map(str::trim) {
            let mut chars = token.chars();
            let first = chars.next()?;
            let (field, value) = if first.is_ascii_alphabetic() {
                (Field::from_letter(first)?, chars.as_str().trim())
            } else {
                (bare.next()?, token)
            };
            let value = value.parse::<f64>().ok()?;
            let slot = &mut fields.0[field as usize];
            if slot.is_some() || !value.is_finite() {
                return None;
            }
            *slot = Some(value);
        }
        Some(fields)
    }

    fn get(&self, field: Field) -> Option<f64> {
        self.0[field as usize]
    }

    fn allows(&self, disallowed: &[Field]) -> bool {
        disallowed.iter().all(|&field| self.get(field).is_none())
    }

    fn point(&self) -> Option<[f64; 2]> {
        Some([self.get(Field::X)?, self.get(Field::Y)?])
    }
}

pub(super) fn parse(
    text: &str,
    mode: GrooveMode,
    corner: Corner,
    along: PanelAxis,
) -> Option<GrooveInput> {
    use Field::*;
    match mode {
        GrooveMode::FaceDimensions => None,
        GrooveMode::EdgeOffset => {
            let fields = Fields::parse(text, &[Offset])?;
            if !fields.allows(&[X, Y]) {
                return None;
            }
            let offset = fields.get(Offset)?;
            let [start, end] = match (fields.get(Start), fields.get(End), fields.get(Length)) {
                (Some(s), Some(e), None) => [s, e],
                (Some(s), None, Some(l)) => [s, s + l],
                (None, Some(e), Some(l)) => [e - l, e],
                _ => return None,
            };
            if offset < 0. || !end.is_finite() || start < 0. || end <= start {
                return None;
            }
            with_dimensions(
                Location::Edge(EdgeExtent {
                    offset,
                    ends: [start, end],
                    corner,
                }),
                &fields,
                None,
            )
        }
        GrooveMode::Points => {
            let mut groups = text
                .split([',', '\n'])
                .map(str::trim)
                .filter(|group| !group.is_empty());
            let first = Fields::parse(groups.next()?, &[X, Y])?;
            let start = first.point()?;
            if !first.allows(&[Offset, Start, End]) {
                return None;
            }
            if let Some(group) = groups.next() {
                let second = Fields::parse(group, &[X, Y])?;
                if groups.next().is_some()
                    || !first.allows(&[Length])
                    || !second.allows(&[Offset, Start, End, Length])
                {
                    return None;
                }
                let end = second.point()?;
                with_dimensions(Location::Points([start, end]), &first, Some(&second))
            } else {
                let length = first.get(Length)?;
                let axis = usize::from(along == PanelAxis::V);
                let mut end = start;
                end[axis] += length;
                if length <= 0. || !end[axis].is_finite() {
                    return None;
                }
                with_dimensions(Location::Points([start, end]), &first, None)
            }
        }
    }
}

fn with_dimensions(
    location: Location,
    first: &Fields,
    second: Option<&Fields>,
) -> Option<GrooveInput> {
    let dimension = |field| match (
        first.get(field),
        second.and_then(|fields| fields.get(field)),
    ) {
        (None, None) => Some(None),
        (Some(value), None) | (None, Some(value)) if value > 0. => Some(Some(value)),
        _ => None,
    };
    Some(GrooveInput {
        location,
        width: dimension(Field::Width)?,
        depth: dimension(Field::Depth)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groove_edge_extent_forms_preserve_the_near_edge_offset_and_corner() {
        for entry in ["O40;S80;E320", "40;S80;L240", "O40;L240;E320"] {
            let input = parse(
                entry,
                GrooveMode::EdgeOffset,
                Corner::UpperRight,
                PanelAxis::U,
            )
            .unwrap();
            let Location::Edge(extent) = input.location else {
                panic!("expected an edge extent")
            };
            assert_eq!(
                extent.points(PanelEdgeName::VEnd, [600., 400.], 10.),
                [[520., 355.], [280., 355.]]
            );
        }
        assert!(
            parse(
                "O40;S8;E3",
                GrooveMode::EdgeOffset,
                Corner::LowerLeft,
                PanelAxis::U
            )
            .is_none()
        );
    }

    #[test]
    fn groove_points_and_length_parse_with_independent_width_and_depth() {
        for text in ["100;100;L150;Z4;W10", "X100;Y100;Z4, X250;Y100;W10"] {
            let input = parse(text, GrooveMode::Points, Corner::LowerLeft, PanelAxis::U).unwrap();
            let Location::Points(points) = input.location else {
                panic!("expected exactly two points")
            };
            assert_eq!(points, [[100., 100.], [250., 100.]]);
            assert_eq!((input.width, input.depth), (Some(10.), Some(4.)));
        }
        for text in [
            "100;100;L0",
            "100;100;Z4, 250;100;Z5",
            "100;100;L3, 250;100",
        ] {
            assert!(parse(text, GrooveMode::Points, Corner::LowerLeft, PanelAxis::U).is_none());
        }
    }
}

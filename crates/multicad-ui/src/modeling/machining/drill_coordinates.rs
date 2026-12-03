use crate::egui;

pub(super) fn entry_id() -> egui::Id {
    egui::Id::new("wood-drill-coordinate-entry")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Corner {
    #[default]
    LowerLeft,
    LowerRight,
    UpperRight,
    UpperLeft,
}

impl Corner {
    pub(super) const ALL: [Self; 4] = [
        Self::LowerLeft,
        Self::LowerRight,
        Self::UpperRight,
        Self::UpperLeft,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::LowerLeft => "Lower left",
            Self::LowerRight => "Lower right",
            Self::UpperRight => "Upper right",
            Self::UpperLeft => "Upper left",
        }
    }

    fn at_axis_ends(self) -> [bool; 2] {
        [
            matches!(self, Self::LowerRight | Self::UpperRight),
            matches!(self, Self::UpperRight | Self::UpperLeft),
        ]
    }

    pub(super) fn to_face(self, coordinates: [f64; 2], size: [f64; 2]) -> [f64; 2] {
        let from_end = self.at_axis_ends();
        std::array::from_fn(|i| {
            if from_end[i] {
                size[i] - coordinates[i]
            } else {
                coordinates[i]
            }
        })
    }
}

#[derive(Default)]
pub(super) struct CoordinateEntry {
    pub(super) text: String,
    pub(super) error: Option<String>,
    pub(super) corner: Corner,
}

impl CoordinateEntry {
    pub(super) fn cycle_corner(&mut self) {
        self.corner = match self.corner {
            Corner::LowerLeft => Corner::LowerRight,
            Corner::LowerRight => Corner::UpperRight,
            Corner::UpperRight => Corner::UpperLeft,
            Corner::UpperLeft => Corner::LowerLeft,
        };
    }

    pub(super) fn corner_offset(&self, size: [f64; 2]) -> [f64; 2] {
        let from_end = self.corner.at_axis_ends();
        std::array::from_fn(|i| if from_end[i] { size[i] } else { 0. })
    }

    pub(super) fn to_face(&self, coordinates: [f64; 2], size: [f64; 2]) -> [f64; 2] {
        self.corner.to_face(coordinates, size)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DrillRow {
    pub(super) at: [f64; 2],
    pub(super) depth: Option<f64>,
    pub(super) diameter: Option<f64>,
}

impl DrillRow {
    pub(super) fn new(at: [f64; 2]) -> Self {
        Self {
            at,
            depth: None,
            diameter: None,
        }
    }

    fn with_overrides(text: &str) -> Option<Self> {
        let mut fields = text.split(';').map(str::trim);
        let mut row = Self::new([number(fields.next()?)?, number(fields.next()?)?]);
        for field in fields {
            let mut field = field.chars();
            let target = match field.next()?.to_ascii_uppercase() {
                'Z' => &mut row.depth,
                'D' => &mut row.diameter,
                _ => return None,
            };
            let value = number(field.as_str())?;
            if target.is_some() || value <= 0. {
                return None;
            }
            *target = Some(value);
        }
        Some(row)
    }

    pub(super) fn text(self) -> String {
        let [u, v] = self.at;
        if self.depth.is_none() && self.diameter.is_none() {
            return format!("{u}, {v}");
        }
        let mut text = format!("{u};{v}");
        if let Some(depth) = self.depth {
            text.push_str(&format!(";Z{depth}"));
        }
        if let Some(diameter) = self.diameter {
            text.push_str(&format!(";D{diameter}"));
        }
        text
    }
}

pub(super) fn number(value: &str) -> Option<f64> {
    let value = value.trim().parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

pub(super) fn parse_entry(input: &str) -> Result<Vec<DrillRow>, String> {
    input
        .lines()
        .filter(|line| !line.trim().is_empty())
        .flat_map(|line| line.split(','))
        .enumerate()
        .map(|(i, entry)| DrillRow::with_overrides(entry).ok_or_else(|| coordinate_error(i)))
        .collect()
}

pub(super) fn parse_list(text: &str) -> Result<Vec<DrillRow>, String> {
    let mut rows = vec![];
    for (i, line) in text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        if line.contains(';') {
            for entry in line.split(',') {
                rows.push(DrillRow::with_overrides(entry).ok_or_else(|| coordinate_error(i))?);
            }
        } else {
            let invalid = || {
                crate::localization::localized_format!(
                    "Hole line {} must be \"u, v\" in millimeters",
                    "Zeile {} der Bohrungsliste muss „u, v“ in Millimetern angeben.",
                    i + 1
                )
            };
            let Some((u, v)) = line.split_once(',') else {
                return Err(invalid());
            };
            rows.push(DrillRow::new([
                number(u).ok_or_else(invalid)?,
                number(v).ok_or_else(invalid)?,
            ]));
        }
    }
    Ok(rows)
}

fn coordinate_error(index: usize) -> String {
    crate::localization::localized_format!(
        "Hole {} needs X and Y in millimeters, with optional positive Z depth and D diameter.",
        "Bohrung {} benötigt X und Y in Millimetern sowie optional eine positive Z-Tiefe und einen positiven D-Durchmesser.",
        index + 1
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_complete_coordinate_set_and_keeps_each_override() {
        let rows = parse_entry("100;100;Z10;D6, 150;150;Z12;D8\n 200.25;250").unwrap();
        assert_eq!(rows[0].at, [100., 100.]);
        assert_eq!((rows[0].depth, rows[0].diameter), (Some(10.), Some(6.)));
        assert_eq!((rows[1].depth, rows[1].diameter), (Some(12.), Some(8.)));
        let text = rows
            .iter()
            .map(|row| row.text())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(parse_list(&text).unwrap(), rows);
        for invalid in ["1;2;Z0", "1;2;D-6", "1;2;Z3;Z4", "1;NaN", "1;2, bad"] {
            assert!(parse_entry(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn each_corner_measures_positive_offsets_into_the_face() {
        let mut entry = CoordinateEntry::default();
        for at in [[25., 30.], [975., 30.], [975., 470.], [25., 470.]] {
            assert_eq!(entry.to_face([25., 30.], [1000., 500.]), at);
            entry.cycle_corner();
        }
        assert_eq!(entry.corner, Corner::LowerLeft);
    }
}

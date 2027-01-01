//! Vertical openings are keyed to the fixed shelf below, not to row order.
//! Adjustable shelves live inside openings and do not split their doors.
use super::*;

pub const MAX_CABINET_COLUMNS: u8 = 8;
pub(super) fn one_column() -> u8 {
    1
}
pub(super) fn is_one_column(v: &u8) -> bool {
    *v == 1
}
fn equal_split(v: &f64) -> bool {
    *v == 50.
}
fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CabinetHinge {
    #[default]
    Swing,
    Piano,
    Barrel,
}
fn legacy_hinge() -> CabinetHinge {
    CabinetHinge::Barrel
}
fn barrel(hinge: &CabinetHinge) -> bool {
    *hinge == CabinetHinge::Barrel
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CabinetLip {
    #[default]
    None,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CabinetCompartment {
    /// Zero for the base, otherwise the stable fixed shelf key plus one.
    pub bay: u32,
    pub doors: u8,
    pub drawers: u8,
    pub pins: bool,
    pub right_hinge: bool,
    /// Zero-based first column. The front covers `span` adjacent cells.
    #[serde(default, skip_serializing_if = "is_default")]
    pub column: u8,
    #[serde(default = "one_column", skip_serializing_if = "is_one_column")]
    pub span: u8,
    #[serde(default, skip_serializing_if = "is_default")]
    pub keep_dividers: bool,
    #[serde(default = "legacy_hinge", skip_serializing_if = "barrel")]
    pub hinge: CabinetHinge,
    #[serde(default = "half", skip_serializing_if = "equal_split")]
    pub left_percent: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub lip: CabinetLip,
    /// Ceiling to centre of the wardrobe rail, or zero to omit it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub rail_drop_mm: u16,
}
fn half() -> f64 {
    50.
}
impl Default for CabinetCompartment {
    fn default() -> Self {
        Self {
            bay: 0,
            doors: 0,
            drawers: 0,
            pins: false,
            right_hinge: false,
            column: 0,
            span: 1,
            keep_dividers: false,
            hinge: CabinetHinge::Swing,
            left_percent: half(),
            lip: CabinetLip::None,
            rail_drop_mm: 0,
        }
    }
}

// Reserve seven low bits for the shelf slot (base and keys 1..=64).
// First-column parts keep their original role across edits and upgrades.
pub fn opening_key(bay: u32, column: u8) -> u32 {
    bay | (u32::from(column) << 7)
}

pub fn bay_label(key: u32) -> String {
    if key >= 128 {
        return format!("{} · Column {}", bay_label(key & 127), 1 + (key >> 7));
    }
    if key == 0 {
        "Base opening".into()
    } else {
        format!("Above shelf {key}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrawerPiece {
    Front,
    Left,
    Right,
    Back,
    Bottom,
}
impl DrawerPiece {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Front => "front",
            Self::Left => "left side",
            Self::Right => "right side",
            Self::Back => "back",
            Self::Bottom => "bottom",
        }
    }
}
impl CabinetCompartment {
    pub fn key(self) -> u32 {
        opening_key(self.bay, self.column)
    }
    pub fn enabled(self) -> bool {
        self.doors != 0 || self.drawers != 0 || self.pins || self.span > 1 || self.rail_drop_mm > 0
    }
    pub(super) fn roles(&self) -> Vec<PanelRole> {
        let bay = self.key();
        let mut roles = vec![];
        for i in 0..self.doors {
            roles.push(PanelRole::Door {
                bay,
                right: if self.doors == 1 {
                    self.right_hinge
                } else {
                    i == 1
                },
            });
        }
        for index in 0..self.drawers {
            for piece in [
                DrawerPiece::Front,
                DrawerPiece::Left,
                DrawerPiece::Right,
                DrawerPiece::Back,
                DrawerPiece::Bottom,
            ] {
                roles.push(PanelRole::Drawer { bay, index, piece });
            }
        }
        roles
    }
}
/// One-based boundary after each column, omitted only inside joined spans.
pub fn divider_columns(
    bay: u32,
    columns: u8,
    rows: &[CabinetCompartment],
) -> impl Iterator<Item = u8> + '_ {
    (1..columns).filter(move |&after| {
        !rows.iter().any(|r| {
            r.bay == bay
                && !r.keep_dividers
                && r.column < after
                && after < r.column.saturating_add(r.span)
        })
    })
}
impl CabinetOptions {
    pub(super) fn dividers(&self, bay: u32) -> impl Iterator<Item = u8> + '_ {
        divider_columns(bay, self.columns, &self.compartments)
    }
    pub(super) fn validate_compartments(&self) -> Result<(), DocumentError> {
        if !(1..=MAX_CABINET_COLUMNS).contains(&self.columns) {
            return Err(invalid("Choose between one and eight cabinet columns"));
        }
        let mut seen = BTreeSet::new();
        for row in &self.compartments {
            if row.span == 0 || row.column.saturating_add(row.span) > self.columns {
                return Err(invalid("The opening must fit within the cabinet columns"));
            }
            if !(1.0..=99.0).contains(&row.left_percent)
                || (row.lip != CabinetLip::None && row.doors != 2)
            {
                return Err(invalid(
                    "Choose a left door width from 1 to 99 percent. A meeting lip requires double doors",
                ));
            }
            if row.span > 1 && row.keep_dividers && (row.drawers > 0 || row.rail_drop_mm > 0) {
                return Err(invalid(
                    "Remove the middle dividers for a continuous drawer or clothes rail",
                ));
            }
            if row.pins && (row.span != self.columns || (row.span > 1 && row.keep_dividers)) {
                return Err(invalid(
                    "Join the full opening to use System 32 rows on both cabinet sides",
                ));
            }
            if (row.column..row.column + row.span).any(|column| !seen.insert((row.bay, column)))
                || row.doors > 2
                || row.drawers > 12
            {
                return Err(invalid(
                    "Overlapping columns cannot share two configurations. Use up to two doors and twelve drawers per opening",
                ));
            }
            if row.bay != 0
                && !self
                    .shelf(row.bay - 1)
                    .is_some_and(|s| s.support == ShelfSupport::Fixed)
            {
                return Err(invalid(format!(
                    "{} needs its fixed divider. Clear this opening before removing or changing that shelf.",
                    bay_label(row.bay)
                )));
            }
        }
        Ok(())
    }
    pub(super) fn wants_pins(&self) -> bool {
        self.compartments.iter().any(|r| r.pins)
            || self
                .shelves
                .iter()
                .any(|s| matches!(s.support, ShelfSupport::System32 { .. }))
    }
}

pub(super) type LocalPanel = (PanelRole, [f64; 3], [f64; 3]);
#[derive(Clone, Debug, PartialEq)]
pub struct CabinetOpening {
    pub key: u32,
    pub left: f64,
    pub right: f64,
    pub floor: f64,
    pub ceiling: f64,
    pub adjustable: Vec<u32>,
    pub(super) rear: f64,
    pub(super) drawer_top: f64,
}

pub(super) fn arrange(
    c: &CabinetOptions,
    boxes: &mut Vec<LocalPanel>,
    w: f64,
    t: f64,
    rear: f64,
    [bottom, ceiling]: [f64; 2],
    support_gap: f64,
) -> Result<Vec<CabinetOpening>, DocumentError> {
    let mut shelves = boxes
        .iter()
        .filter_map(|(role, a, b)| {
            let PanelRole::Shelf { index } = *role else {
                return None;
            };
            Some((
                index,
                a[2],
                b[2],
                c.shelf(index)?.support == ShelfSupport::Fixed,
            ))
        })
        .collect::<Vec<_>>();
    shelves.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut openings = vec![];
    let (mut key, mut floor) = (0, bottom);
    let mut adjustable = Vec::new();
    let mut first = None;
    for (index, lo, hi, fixed) in shelves.into_iter().chain([(0, ceiling, ceiling, true)]) {
        if !fixed {
            first.get_or_insert(lo);
            adjustable.push(index);
            continue;
        }
        let label = bay_label(key);
        let width = (w - (f64::from(c.columns) + 1.) * t) / f64::from(c.columns);
        if width <= 0. || (c.columns > 1 && width < 40.) {
            return Err(invalid(
                "Widen the cabinet or use fewer columns. Each column needs at least 40 mm of clear width",
            ));
        }
        let start = |i: u8| {
            if i == c.columns {
                w
            } else {
                t + f64::from(i) * (width + t)
            }
        };
        let dividers = c.dividers(key).collect::<Vec<_>>();
        if !dividers.is_empty() && !adjustable.is_empty() {
            return Err(invalid(format!(
                "{label}: join all columns here before adding a full-width adjustable shelf, or use a fixed shelf"
            )));
        }
        for after in dividers {
            if lo - floor <= 1e-6 {
                return Err(invalid(format!("{label}: leave height for the divider")));
            }
            let x = start(after);
            boxes.push((
                PanelRole::Divider { bay: key, after },
                [x - t, 0., floor],
                [x, rear, lo],
            ));
        }
        let first_adjustable = first.take();
        let mut column = 0;
        while column < c.columns {
            let row = c
                .compartments
                .iter()
                .find(|r| r.bay == key && r.column == column)
                .copied()
                .unwrap_or(CabinetCompartment {
                    bay: key,
                    column,
                    ..Default::default()
                });
            let mut top = first_adjustable.map_or(lo, |z: f64| z.min(lo) - support_gap.max(12.));
            if row.rail_drop_mm > 0 && first_adjustable.is_none() {
                top = (floor + lo) * 0.5;
            }
            let opening = CabinetOpening {
                key: row.key(),
                left: start(column),
                right: start(column + row.span) - t,
                floor,
                ceiling: lo,
                adjustable: std::mem::take(&mut adjustable),
                rear,
                drawer_top: if row.drawers > 0 { top } else { floor },
            };
            opening.add_contents(row, t, boxes)?;
            openings.push(opening);
            column += row.span;
        }
        key = index + 1;
        floor = hi;
    }
    Ok(openings)
}

pub(super) const SLIDE: f64 = 12.5;

impl CabinetOpening {
    /// Outside edges of a closed leaf, in cabinet-local coordinates. Split
    /// the material width, excluding the 2 mm meeting gap, by the chosen ratio.
    pub fn door_bounds(&self, row: CabinetCompartment, right: bool, t: f64) -> [f64; 2] {
        let overlay = ((t - 2.) * 0.5).min(6.);
        let left = self.left - overlay;
        let end = self.right + overlay;
        let split = left + (end - left - 2.) * (row.left_percent / 100.);
        match (row.doors, right) {
            (2, false) => [left, split],
            (2, true) => [split + 2., end],
            _ => [left, end],
        }
    }

    fn add_contents(
        &self,
        row: CabinetCompartment,
        t: f64,
        boxes: &mut Vec<LocalPanel>,
    ) -> Result<(), DocumentError> {
        let fail = |reason: &str| invalid(format!("{}: {reason}", bay_label(self.key)));
        let width = self.right - self.left;
        if row.doors > 0 && (self.ceiling - self.floor < 128. || width < 100. || t < 8.) {
            return Err(fail(
                "doors need 128 mm clear height, 100 mm clear width and stock at least 8 mm thick for the hinges",
            ));
        }
        if row.drawers > 0 && row.pins && self.adjustable.is_empty() && row.rail_drop_mm == 0 {
            return Err(fail(
                "full-height drawers leave no space for pin rows. Add an adjustable shelf above the drawers or turn off hole rows",
            ));
        }
        let pitch = (self.drawer_top - self.floor) / f64::from(row.drawers.max(1));
        if row.drawers > 0
            && (pitch < 2. * t + 36. || self.rear < 2. * t + 60. || width < 2. * t + 80.)
        {
            return Err(fail(
                "drawer boxes and slides do not fit. Reduce the drawer count, raise the shelf or increase cabinet size",
            ));
        }
        if row.rail_drop_mm > 0 {
            let z = self.ceiling - f64::from(row.rail_drop_mm);
            let radius = 12.5;
            if self.rear < 2. * radius || z + radius > self.ceiling || z - radius < self.drawer_top
            {
                return Err(fail(
                    "the clothes rail needs 25 mm clear depth and radius clearance above the drawers and below the ceiling",
                ));
            }
            if boxes.iter().any(|(role, a, b)| {
                matches!(role, PanelRole::Shelf { .. })
                    && a[1] < self.rear / 2. + radius
                    && b[1] > self.rear / 2. - radius
                    && a[2] < z + radius
                    && b[2] > z - radius
            }) {
                return Err(fail(
                    "the clothes rail crosses a shelf. Change the drop or move the shelf",
                ));
            }
        }
        for role in row.roles() {
            let (min, max) = match role {
                PanelRole::Door { right, .. } => {
                    let [x0, x1] = self.door_bounds(row, right, t);
                    let min_width = match (row.hinge, row.lip) {
                        (CabinetHinge::Swing, CabinetLip::None) => 45.,
                        (CabinetHinge::Swing, _) => 60.,
                        _ => 40.,
                    };
                    if x1 - x0 < min_width {
                        return Err(fail(&format!(
                            "each leaf needs at least {min_width} mm. Adjust the door split or widen the opening"
                        )));
                    }
                    ([x0, -6. - t, self.floor + 2.], [x1, -6., self.ceiling - 2.])
                }
                PanelRole::Drawer { index, piece, .. } => {
                    let z = self.floor + f64::from(index) * pitch;
                    let x = self.left + SLIDE;
                    let right = self.right - SLIDE;
                    let end = self.rear - 6.;
                    match piece {
                        DrawerPiece::Front => (
                            [self.left + 2., 0., z + 2.],
                            [self.right - 2., t, z + pitch - 2.],
                        ),
                        DrawerPiece::Bottom => ([x, t, z + 6.], [right, end, z + 6. + t]),
                        DrawerPiece::Left => ([x, t, z + 6. + t], [x + t, end, z + pitch - 8.]),
                        DrawerPiece::Right => {
                            ([right - t, t, z + 6. + t], [right, end, z + pitch - 8.])
                        }
                        DrawerPiece::Back => (
                            [x + t, end - t, z + 6. + t],
                            [right - t, end, z + pitch - 8.],
                        ),
                    }
                }
                _ => unreachable!(),
            };
            boxes.push((role, min, max));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_doors_reopen_without_more_hardware() {
        let old = serde_json::json!({"bay": 0, "doors": 2, "drawers": 0, "pins": false, "right_hinge": false});
        let row: CabinetCompartment = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(row.hinge, CabinetHinge::Barrel);
        assert_eq!((row.column, row.span, row.left_percent), (0, 1, 50.));
        assert_eq!(serde_json::to_value(row).unwrap(), old);
        let fresh = CabinetCompartment {
            doors: 2,
            ..Default::default()
        };
        assert_eq!(serde_json::to_value(fresh).unwrap()["hinge"], "swing");
    }
}

//! Vertical openings are keyed to the fixed shelf below, not to row order.
//! Adjustable shelves live inside openings and do not split their doors.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CabinetCompartment {
    /// Zero for the base, otherwise the stable fixed shelf key plus one.
    pub bay: u32,
    pub doors: u8,
    pub drawers: u8,
    pub pins: bool,
    pub right_hinge: bool,
}

pub fn bay_label(key: u32) -> String {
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
    pub fn enabled(self) -> bool {
        self.doors != 0 || self.drawers != 0 || self.pins
    }
    pub(super) fn roles(&self) -> Vec<PanelRole> {
        let bay = self.bay;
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
impl CabinetOptions {
    pub(super) fn validate_compartments(&self) -> Result<(), DocumentError> {
        let mut seen = BTreeSet::new();
        for row in &self.compartments {
            if !seen.insert(row.bay) || row.doors > 2 || row.drawers > 12 {
                return Err(invalid(
                    "Use one configuration per opening, with up to two doors and twelve drawers",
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
        let row = c
            .compartments
            .iter()
            .find(|r| r.bay == key)
            .copied()
            .unwrap_or_default();
        let top = first
            .take()
            .map_or(lo, |z: f64| z.min(lo) - support_gap.max(12.));
        let drawer_top = if row.drawers > 0 { top } else { floor };
        openings.push(CabinetOpening {
            key,
            floor,
            ceiling: lo,
            adjustable: std::mem::take(&mut adjustable),
            rear,
            drawer_top,
        });
        if row.enabled() {
            let fail = |reason: &str| invalid(format!("{}: {reason}", bay_label(key)));
            if row.doors > 0 && (lo - floor < 128. || w - 2. * t < 100. || t < 8.) {
                return Err(fail(
                    "doors need 128 mm clear height, 100 mm clear width and stock at least 8 mm thick for the hinges",
                ));
            }
            if row.drawers > 0
                && row.pins
                && openings.last().is_some_and(|o| o.adjustable.is_empty())
            {
                return Err(fail(
                    "full-height drawers leave no space for pin rows. Add an adjustable shelf above the drawers or turn off hole rows",
                ));
            }
            let pitch = (top - floor) / f64::from(row.drawers.max(1));
            if row.drawers > 0 && (pitch < 2. * t + 36. || rear < 2. * t + 60. || w < 4. * t + 80.)
            {
                return Err(fail(
                    "drawer boxes and slides do not fit. Reduce the drawer count, raise the shelf or increase cabinet size",
                ));
            }
            for role in row.roles() {
                let (min, max) = match role {
                    PanelRole::Door { right, .. } => {
                        let x0 = if row.doors == 2 && right {
                            w / 2. + 1.
                        } else {
                            t - 6.
                        };
                        let x1 = if row.doors == 2 && !right {
                            w / 2. - 1.
                        } else {
                            w - t + 6.
                        };
                        ([x0, -6. - t, floor + 2.], [x1, -6., lo - 2.])
                    }
                    PanelRole::Drawer { index, piece, .. } => {
                        let z = floor + f64::from(index) * pitch;
                        let x = t + SLIDE;
                        let end = rear - 6.;
                        match piece {
                            DrawerPiece::Front => {
                                ([t + 2., 0., z + 2.], [w - t - 2., t, z + pitch - 2.])
                            }
                            DrawerPiece::Bottom => ([x, t, z + 6.], [w - x, end, z + 6. + t]),
                            DrawerPiece::Left => ([x, t, z + 6. + t], [x + t, end, z + pitch - 8.]),
                            DrawerPiece::Right => {
                                ([w - x - t, t, z + 6. + t], [w - x, end, z + pitch - 8.])
                            }
                            DrawerPiece::Back => (
                                [x + t, end - t, z + 6. + t],
                                [w - x - t, end, z + pitch - 8.],
                            ),
                        }
                    }
                    _ => unreachable!(),
                };
                boxes.push((role, min, max));
            }
        }
        key = index + 1;
        floor = hi;
    }
    Ok(openings)
}

pub(super) const SLIDE: f64 = 12.5;

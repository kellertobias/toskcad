//! Typed Cabinet input over the canonical cabinetry definition.
use super::*;

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SupportArgs {
    Fixed,
    /// Zero-based level on the 32 mm grid, measured from pins.start above the
    /// bottom panel top. The underside rests one pin radius above its hole.
    System32 {
        level: u32,
    },
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShelfArgs {
    /// Stable slot 0–63. Keep it when reordering or editing; omit a row to remove it.
    pub key: u32,
    /// Fixed shelves: local floor to underside. Adjustable shelves: optional
    /// retained fixed position for switching support later.
    #[serde(default)]
    pub underside: Option<Quantity>,
    /// Finished front-to-back depth, without silently trimming it at the back.
    pub depth: Quantity,
    /// Distance from the inside back to the rear edge. New shelves default to zero.
    #[serde(default)]
    pub rear_setback: Option<Quantity>,
    /// Omit to inherit the default shelf stock.
    #[serde(default)]
    pub stock: Option<String>,
    pub support: SupportArgs,
}
#[derive(Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JoineryArg {
    #[default]
    Dowels,
    Domino,
}
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PinArgs {
    #[serde(default)]
    pub diameter: Option<Quantity>,
    #[serde(default)]
    pub depth: Option<Quantity>,
    /// First hole center above the bottom panel's top (default 37 mm).
    #[serde(default)]
    pub start: Option<Quantity>,
    #[serde(default)]
    pub end_clearance: Option<Quantity>,
    #[serde(default)]
    pub front_inset: Option<Quantity>,
    #[serde(default)]
    pub rear_inset: Option<Quantity>,
}
impl PinArgs {
    fn spec(&self, d: &Document, e: &EvaluatedParameters) -> Result<model::CabinetPins, ToolError> {
        let or = |v: &Option<Quantity>, default: f64| {
            opt(v, d, e).map(|v| v.unwrap_or_else(|| length(default)))
        };
        Ok(model::CabinetPins {
            diameter: or(&self.diameter, 5.)?,
            depth: or(&self.depth, 12.)?,
            start: or(&self.start, 37.)?,
            end_clearance: or(&self.end_clearance, 37.)?,
            front_inset: or(&self.front_inset, 37.)?,
            rear_inset: or(&self.rear_inset, 37.)?,
        })
    }
}
#[derive(Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HingeArg {
    #[default]
    Swing,
    Piano,
    Barrel,
}
#[derive(Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LipArg {
    #[default]
    None,
    Left,
    Right,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompartmentArgs {
    /// 0 starts at the cabinet bottom. Otherwise one plus the fixed shelf key.
    pub bay: u32,
    /// First column, counted from the left starting at 0.
    #[serde(default)]
    pub column: u8,
    /// Adjacent columns covered by this opening. Defaults to 1.
    #[serde(default)]
    pub span: Option<u8>,
    /// Keep partitions behind a wide door. A spanning drawer or clothes rail needs a clear opening.
    #[serde(default)]
    pub keep_dividers: bool,
    /// 0 for an open front, 1 for a single leaf, 2 for a pair.
    #[serde(default)]
    pub doors: u8,
    #[serde(default)]
    pub drawers: u8,
    #[serde(default)]
    pub pins: bool,
    /// Hang a single leaf on the right instead of the left.
    #[serde(default)]
    pub right_hinge: bool,
    /// Swing hinges (default), a full-height piano hinge or legacy barrels.
    #[serde(default)]
    pub hinge: HingeArg,
    /// Left leaf's percentage of a double door, excluding the gap. Defaults to 50.
    #[serde(default)]
    pub left_percent: Option<f64>,
    /// Leaf carrying the optional meeting lip on a double door.
    #[serde(default)]
    pub lip: LipArg,
    /// Drop from the opening ceiling to the clothes rail axis, in mm. Zero omits the rail.
    #[serde(default)]
    pub rail_drop_mm: u16,
}
impl CompartmentArgs {
    fn definition(&self) -> model::CabinetCompartment {
        model::CabinetCompartment {
            bay: self.bay,
            column: self.column,
            span: self.span.unwrap_or(1),
            keep_dividers: self.keep_dividers,
            doors: self.doors,
            drawers: self.drawers,
            pins: self.pins,
            right_hinge: self.right_hinge,
            hinge: match self.hinge {
                HingeArg::Swing => model::CabinetHinge::Swing,
                HingeArg::Piano => model::CabinetHinge::Piano,
                HingeArg::Barrel => model::CabinetHinge::Barrel,
            },
            left_percent: self.left_percent.unwrap_or(50.),
            lip: match self.lip {
                LipArg::None => model::CabinetLip::None,
                LipArg::Left => model::CabinetLip::Left,
                LipArg::Right => model::CabinetLip::Right,
            },
            rail_drop_mm: self.rail_drop_mm,
        }
    }
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CabinetArgs {
    /// Floor to bottom-panel underside; no front recess is implied.
    pub toe_clearance: Quantity,
    #[serde(default)]
    pub front_plinth: bool,
    #[serde(default)]
    pub upper_rail_height: Option<Quantity>,
    #[serde(default)]
    pub rear_plinth: bool,
    pub shelf_stock: String,
    pub shelves: Vec<ShelfArgs>,
    /// 1–8 equal-width columns. Omission retains the current count or starts with one.
    #[serde(default)]
    pub columns: Option<u8>,
    /// Replace the opening list. Omit to keep existing openings, or pass [] to clear them.
    #[serde(default)]
    pub compartments: Option<Vec<CompartmentArgs>>,
    #[serde(default)]
    pub joinery: JoineryArg,
    #[serde(default)]
    pub dowels: DowelArgs,
    #[serde(default)]
    pub domino: TenonArgs,
    #[serde(default)]
    pub pins: PinArgs,
}
impl CabinetArgs {
    pub(super) fn definition(
        &self,
        d: &Document,
        e: &EvaluatedParameters,
        previous: Option<&model::CabinetOptions>,
    ) -> Result<model::CabinetOptions, ToolError> {
        if self.shelves.len() > model::MAX_SHELVES
            || self
                .shelves
                .iter()
                .any(|s| s.key as usize >= model::MAX_SHELVES)
        {
            return Err(ToolError::invalid(
                "Cabinet shelves need at most 64 rows with stable keys from 0 to 63",
            ));
        }
        let shelves = self
            .shelves
            .iter()
            .map(|s| {
                let underside = match &s.underside {
                    Some(value) => q(value, d, e)?,
                    None if matches!(s.support, SupportArgs::Fixed) => {
                        return Err(ToolError::invalid(format!(
                            "Fixed shelf {} needs underside measured from the floor",
                            s.key + 1
                        )));
                    }
                    None => previous
                        .and_then(|c| c.shelf(s.key))
                        .map_or_else(|| length(0.), |s| s.underside.clone()),
                };
                Ok(model::CabinetShelf {
                    key: s.key,
                    underside,
                    depth: q(&s.depth, d, e)?,
                    rear_setback: match &s.rear_setback {
                        Some(gap) => Some(q(gap, d, e)?),
                        None => previous
                            .and_then(|c| c.shelf(s.key))
                            .map_or_else(|| Some(length(0.)), |old| old.rear_setback.clone()),
                    },
                    stock: s.stock.as_deref().map(id).transpose()?,
                    support: match s.support {
                        SupportArgs::Fixed => model::ShelfSupport::Fixed,
                        SupportArgs::System32 { level } => model::ShelfSupport::System32 { level },
                    },
                })
            })
            .collect::<Result<_, ToolError>>()?;
        Ok(model::CabinetOptions {
            toe_clearance: q(&self.toe_clearance, d, e)?,
            front_plinth: self.front_plinth,
            upper_rail_height: opt(&self.upper_rail_height, d, e)?,
            rear_plinth: self.rear_plinth,
            shelf_stock: id(&self.shelf_stock)?,
            shelves,
            columns: self
                .columns
                .or_else(|| previous.map(|c| c.columns))
                .unwrap_or(1),
            compartments: self.compartments.as_ref().map_or_else(
                || previous.map(|c| c.compartments.clone()).unwrap_or_default(),
                |rows| rows.iter().map(CompartmentArgs::definition).collect(),
            ),
            joinery: match self.joinery {
                JoineryArg::Dowels => {
                    model::CabinetJoinery::Dowels(Box::new(self.dowels.spec(d, e)?))
                }
                JoineryArg::Domino => {
                    model::CabinetJoinery::Domino(Box::new(self.domino.spec(d, e)?))
                }
            },
            pins: self.pins.spec(d, e)?,
        })
    }
}

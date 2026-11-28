//! Fixture-table location plans for weldments (CAD-102), an optional
//! extension. A `fixture.table` holds a hole grid and the fixture inventory
//! (round pegs, rectangular pegs spanning several holes and distance
//! spacers). A `fixture.setup` places one welded frame, or a set of member
//! Parts, on a table and lists the fixtures located for it, placed by hand
//! or by the auto-solver.
//!
//! Positions are authored setup guidance only. Nothing here computes
//! distortion, strength, clamping force or fixture safety, and the basic
//! weldment workflow never depends on a table or setup.
//!
//! Table coordinates are millimeters in the table plane: x and y from the
//! table origin (a table corner) and z up from the table top.
mod analysis;
mod geometry;
mod solver;
pub use analysis::*;
pub use geometry::*;
pub use solver::*;

use super::{
    common::{error, revision},
    source::invalid,
};
use crate::{
    commands::{Actor, CommandError, Prepared, Request, Session},
    document::{Definition, Document, DocumentError, Entity, EntityData, EntityId, Link, Mutation},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const FIXTURE_TABLE_KIND: &str = "fixture.table";
pub const FIXTURE_TABLE_CAPABILITY: &str = "fixture.table.1";
pub const FIXTURE_SETUP_KIND: &str = "fixture.setup";
pub const FIXTURE_SETUP_CAPABILITY: &str = "fixture.setup.1";
/// Holes along one table axis.
pub const MAX_TABLE_HOLES: u32 = 1000;
pub const MAX_FIXTURE_TYPES: usize = 256;
pub const MAX_SETUP_FIXTURES: usize = 1024;
/// Largest table dimension, pitch or fixture size in millimeters.
pub const MAX_TABLE_MM: f64 = 100_000.;
/// The label every fixture plan and report carries (acceptance 3).
pub const SETUP_GUIDANCE: &str = "Fixture positions are authored setup guidance. No distortion, strength, clamping or fixture-safety analysis is made.";
const MAX_TEXT: usize = 1000;
/// Annotations one fixture plan may place.
pub const MAX_PLAN_ANNOTATIONS: u32 = 1 << 16;
const PLAN_SALT: u128 = 0x6669_7874_7572_655f_706c_616e; // "fixture_plan"
/// The identity of the `index`th drawing annotation of `setup`'s fixture
/// plan. Placing a plan again reuses these, so it replaces that plan only.
pub fn fixture_plan_annotation_id(setup: EntityId, index: u32) -> EntityId {
    EntityId::from_uuid_bits(setup.uuid_bits() ^ ((PLAN_SALT << 32) | u128::from(index)))
}
/// Whether a drawing annotation belongs to `setup`'s fixture plan.
pub fn is_fixture_plan_annotation(setup: EntityId, annotation: EntityId) -> bool {
    let x = annotation.uuid_bits() ^ setup.uuid_bits();
    x >> 32 == PLAN_SALT && (x & 0xffff_ffff) < u128::from(MAX_PLAN_ANNOTATIONS)
}

/// The hole grid of a fixture table. Hole (0, 0) lies at `first_hole_mm`
/// from the table origin; hole (i, j) is `pitch_mm` further per step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableGrid {
    pub pitch_mm: [f64; 2],
    pub hole_diameter_mm: f64,
    pub holes: [u32; 2],
    pub first_hole_mm: [f64; 2],
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FixtureKind {
    /// A round peg in one hole; it locates a member with its outside.
    RoundPeg { outer_diameter_mm: f64 },
    /// A rectangular stop seated in `holes` (x by y, at least two holes),
    /// `size_mm` outside along the same axes, centered on its hole span.
    RectangularPeg { holes: [u32; 2], size_mm: [f64; 2] },
    /// A distance block set between a peg and a member face to close the
    /// gap the hole grid leaves. `length_mm` runs along the face.
    Spacer { thickness_mm: f64, length_mm: f64 },
}
/// One kind of fixture and how many the table has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureType {
    pub id: EntityId,
    pub name: String,
    pub kind: FixtureKind,
    /// Height above the table top.
    pub height_mm: f64,
    pub quantity: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureTable {
    pub grid: TableGrid,
    /// Table top size; the hole span plus the first-hole margin on both
    /// sides when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_mm: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixtures: Vec<FixtureType>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// What a setup places on the table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SetupScope {
    /// Every member of a `weldment.frame`; the frame plane lies on the table.
    Frame { frame: EntityId },
    /// Weldment member Parts; world XY lies on the table.
    Parts { parts: Vec<EntityId> },
}
/// How the scope lies on the table. The scope's base plane (frame plane or
/// world XY) is turned over about its x axis when `flip`, turned by
/// `rotation_deg` about the table normal, moved by `position_mm`, and
/// lowered or raised so its lowest point is `lift_mm` above the table top.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FramePlacement {
    pub position_mm: [f64; 2],
    #[serde(default)]
    pub rotation_deg: f64,
    #[serde(default)]
    pub flip: bool,
    #[serde(default)]
    pub lift_mm: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FixturePosition {
    /// Pegs: the hole, or for a rectangular peg the lowest hole of its span;
    /// `quarter_turn` swaps the span axes.
    Hole {
        hole: [u32; 2],
        #[serde(default)]
        quarter_turn: bool,
    },
    /// Spacers: center in table coordinates and the direction of the
    /// thickness, counterclockwise from table x.
    Free { center_mm: [f64; 2], angle_deg: f64 },
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlacedBy {
    #[default]
    Authored,
    /// Placed by the auto-solver; still authored guidance once kept.
    Solver,
}
fn authored(by: &PlacedBy) -> bool {
    *by == PlacedBy::Authored
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacedFixture {
    pub id: EntityId,
    /// Fixture ID shown on plans, unique in the setup, e.g. "F1".
    pub mark: String,
    /// The fixture type in the table inventory.
    pub fixture: EntityId,
    pub position: FixturePosition,
    /// Overrides the type height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_mm: Option<f64>,
    /// The member Part this fixture locates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<EntityId>,
    /// Welds this fixture relates to, e.g. "remove after W3".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub welds: Vec<EntityId>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "authored")]
    pub placed_by: PlacedBy,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureSetup {
    pub table: EntityId,
    pub scope: SetupScope,
    pub placement: FramePlacement,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixtures: Vec<PlacedFixture>,
    /// Largest gap between a fixture and the member face it locates that
    /// still counts as contact.
    #[serde(default = "default_tolerance")]
    pub contact_tolerance_mm: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}
pub const DEFAULT_CONTACT_TOLERANCE_MM: f64 = 0.5;
fn default_tolerance() -> f64 {
    DEFAULT_CONTACT_TOLERANCE_MM
}

fn text_ok(value: &str, what: &str, max: usize) -> Result<(), DocumentError> {
    if value.len() > max || value.chars().any(|c| c.is_control() && c != '\n') {
        return Err(invalid(format!(
            "{what} is longer than {max} bytes or contains control characters"
        )));
    }
    Ok(())
}
fn positive(v: f64, what: &str) -> Result<(), DocumentError> {
    if v.is_finite() && v > 0. && v <= MAX_TABLE_MM {
        Ok(())
    } else {
        Err(invalid(format!(
            "{what} must be more than 0 and at most {MAX_TABLE_MM} mm"
        )))
    }
}
fn coordinate(v: f64, what: &str) -> Result<(), DocumentError> {
    if v.is_finite() && v.abs() <= MAX_TABLE_MM {
        Ok(())
    } else {
        Err(invalid(format!(
            "{what} must be finite and within ±{MAX_TABLE_MM} mm"
        )))
    }
}

impl TableGrid {
    pub fn validate(&self) -> Result<(), DocumentError> {
        positive(self.pitch_mm[0], "The grid pitch in x")?;
        positive(self.pitch_mm[1], "The grid pitch in y")?;
        positive(self.hole_diameter_mm, "The hole diameter")?;
        if self.hole_diameter_mm >= self.pitch_mm[0].min(self.pitch_mm[1]) {
            return Err(invalid("Holes must be smaller than the grid pitch"));
        }
        if self.holes.iter().any(|n| *n == 0 || *n > MAX_TABLE_HOLES) {
            return Err(invalid(format!(
                "A table has 1–{MAX_TABLE_HOLES} holes along each axis"
            )));
        }
        for v in self.first_hole_mm {
            if !(v.is_finite() && v >= self.hole_diameter_mm / 2. && v <= MAX_TABLE_MM) {
                return Err(invalid(
                    "The first hole must lie at least a hole radius inside the table origin",
                ));
            }
        }
        Ok(())
    }
}
impl FixtureTable {
    /// The table top size.
    pub fn size(&self) -> [f64; 2] {
        self.size_mm.unwrap_or_else(|| {
            let g = &self.grid;
            std::array::from_fn(|i| {
                2. * g.first_hole_mm[i] + f64::from(g.holes[i] - 1) * g.pitch_mm[i]
            })
        })
    }
    pub fn fixture(&self, id: EntityId) -> Option<&FixtureType> {
        self.fixtures.iter().find(|f| f.id == id)
    }
    pub fn validate(&self) -> Result<(), DocumentError> {
        let g = &self.grid;
        g.validate()?;
        text_ok(&self.notes, "The table notes", MAX_TEXT)?;
        if let Some(size) = self.size_mm {
            positive(size[0], "The table length")?;
            positive(size[1], "The table width")?;
        }
        let size = self.size();
        for (i, side) in size.into_iter().enumerate() {
            let last = g.first_hole_mm[i] + f64::from(g.holes[i] - 1) * g.pitch_mm[i];
            if !(side.is_finite() && last + g.hole_diameter_mm / 2. <= side + 1e-9)
                || side > MAX_TABLE_MM
            {
                return Err(invalid("Every hole must lie on the table top"));
            }
        }
        if self.fixtures.len() > MAX_FIXTURE_TYPES {
            return Err(invalid(format!(
                "A table holds at most {MAX_FIXTURE_TYPES} fixture types"
            )));
        }
        let (mut ids, mut names) = (BTreeSet::new(), BTreeSet::new());
        for f in &self.fixtures {
            if f.id.is_nil() || !ids.insert(f.id) {
                return Err(invalid("Fixture types need distinct identities"));
            }
            if f.name.trim().is_empty() || !names.insert(f.name.trim()) {
                return Err(invalid("Fixture types need distinct names"));
            }
            text_ok(&f.name, "A fixture type name", 256)?;
            positive(f.height_mm, "A fixture height")?;
            if f.quantity > MAX_SETUP_FIXTURES as u32 {
                return Err(invalid(format!(
                    "A fixture type has at most {MAX_SETUP_FIXTURES} pieces"
                )));
            }
            match &f.kind {
                FixtureKind::RoundPeg { outer_diameter_mm } => {
                    positive(*outer_diameter_mm, "A peg outer diameter")?;
                    if *outer_diameter_mm < g.hole_diameter_mm {
                        return Err(invalid(format!(
                            "{} is narrower than the table holes it sits in",
                            f.name
                        )));
                    }
                }
                FixtureKind::RectangularPeg { holes, size_mm } => {
                    if holes.contains(&0)
                        || holes[0] * holes[1] < 2
                        || holes[0] > g.holes[0].max(g.holes[1])
                        || holes[1] > g.holes[0].max(g.holes[1])
                    {
                        return Err(invalid(format!(
                            "{} must span at least two holes of the table",
                            f.name
                        )));
                    }
                    for side in size_mm {
                        positive(*side, "A rectangular peg size")?;
                    }
                    // Seated in either orientation, it covers its holes.
                    let span = |n: u32, p: f64| f64::from(n - 1) * p + g.hole_diameter_mm;
                    let min_pitch = g.pitch_mm[0].min(g.pitch_mm[1]);
                    if size_mm[0] + 1e-9 < span(holes[0], min_pitch)
                        || size_mm[1] + 1e-9 < span(holes[1], min_pitch)
                    {
                        return Err(invalid(format!(
                            "{} is smaller than the holes it spans",
                            f.name
                        )));
                    }
                }
                FixtureKind::Spacer {
                    thickness_mm,
                    length_mm,
                } => {
                    positive(*thickness_mm, "A spacer thickness")?;
                    positive(*length_mm, "A spacer length")?;
                }
            }
        }
        Ok(())
    }
    fn entity_data(&self) -> Result<EntityData, DocumentError> {
        self.validate()?;
        Ok(EntityData::Extension {
            definition: definition(FIXTURE_TABLE_KIND, self)?,
            inputs: vec![],
        })
    }
}

impl PlacedFixture {
    pub fn new(mark: impl Into<String>, fixture: EntityId, position: FixturePosition) -> Self {
        Self {
            id: EntityId::new(),
            mark: mark.into(),
            fixture,
            position,
            height_mm: None,
            member: None,
            welds: vec![],
            notes: String::new(),
            placed_by: PlacedBy::Authored,
        }
    }
    /// Height above the table top: the override, else the type height.
    pub fn height(&self, kind: &FixtureType) -> f64 {
        self.height_mm.unwrap_or(kind.height_mm)
    }
}

impl FixtureSetup {
    pub fn new(table: EntityId, scope: SetupScope) -> Self {
        Self {
            table,
            scope,
            placement: FramePlacement::default(),
            fixtures: vec![],
            contact_tolerance_mm: DEFAULT_CONTACT_TOLERANCE_MM,
            notes: String::new(),
        }
    }
    pub fn fixture(&self, id: EntityId) -> Option<&PlacedFixture> {
        self.fixtures.iter().find(|f| f.id == id)
    }
    /// Structural checks that need no document.
    pub fn validate(&self) -> Result<(), DocumentError> {
        if self.table.is_nil() {
            return Err(invalid("A fixture setup needs its fixture table"));
        }
        match &self.scope {
            SetupScope::Frame { frame } if frame.is_nil() => {
                return Err(invalid("A fixture setup needs the frame it places"));
            }
            SetupScope::Parts { parts } => {
                if parts.is_empty() || parts.len() > MAX_SETUP_FIXTURES {
                    return Err(invalid(format!(
                        "A fixture setup places 1–{MAX_SETUP_FIXTURES} member Parts"
                    )));
                }
                if parts.iter().any(EntityId::is_nil)
                    || parts.iter().collect::<BTreeSet<_>>().len() != parts.len()
                {
                    return Err(invalid("A fixture setup names each member Part once"));
                }
            }
            SetupScope::Frame { .. } => {}
        }
        let p = &self.placement;
        coordinate(p.position_mm[0], "The frame position in x")?;
        coordinate(p.position_mm[1], "The frame position in y")?;
        coordinate(p.lift_mm, "The frame lift")?;
        if !(p.rotation_deg.is_finite() && p.rotation_deg.abs() <= 360.) {
            return Err(invalid("The frame rotation must be within ±360°"));
        }
        if p.lift_mm < 0. {
            return Err(invalid("The frame cannot sit below the table top"));
        }
        if !(self.contact_tolerance_mm.is_finite()
            && (0.0..=10.).contains(&self.contact_tolerance_mm))
        {
            return Err(invalid("The contact tolerance must be 0–10 mm"));
        }
        text_ok(&self.notes, "The setup notes", MAX_TEXT)?;
        if self.fixtures.len() > MAX_SETUP_FIXTURES {
            return Err(invalid(format!(
                "A setup holds at most {MAX_SETUP_FIXTURES} fixtures"
            )));
        }
        let (mut ids, mut marks) = (BTreeSet::new(), BTreeSet::new());
        for f in &self.fixtures {
            if f.id.is_nil() || !ids.insert(f.id) {
                return Err(invalid("Placed fixtures need distinct identities"));
            }
            if f.mark.trim().is_empty() {
                return Err(invalid("A placed fixture needs an ID, for example F1"));
            }
            text_ok(&f.mark, "A fixture ID", 32)?;
            if !marks.insert(f.mark.trim()) {
                return Err(invalid(format!(
                    "Fixture ID {} is used twice; IDs identify fixtures on plans",
                    f.mark.trim()
                )));
            }
            text_ok(&f.notes, "Fixture notes", MAX_TEXT)?;
            if let Some(h) = f.height_mm {
                positive(h, "A fixture height")?;
            }
            if f.member.is_some_and(|m| m.is_nil())
                || f.welds.iter().any(EntityId::is_nil)
                || f.welds.iter().collect::<BTreeSet<_>>().len() != f.welds.len()
                || f.welds.len() > 64
            {
                return Err(invalid(
                    "Fixture member and weld references must be distinct identities",
                ));
            }
            if let FixturePosition::Free {
                center_mm,
                angle_deg,
            } = &f.position
            {
                coordinate(center_mm[0], "A spacer position")?;
                coordinate(center_mm[1], "A spacer position")?;
                if !(angle_deg.is_finite() && angle_deg.abs() <= 360.) {
                    return Err(invalid("A spacer angle must be within ±360°"));
                }
            }
        }
        Ok(())
    }
    /// Checks against the table: types exist, positions suit their kind,
    /// pegs lie in real holes, a hole holds one peg and no type is used more
    /// often than the table has it.
    pub fn validate_on(&self, table: &FixtureTable) -> Result<(), DocumentError> {
        self.validate()?;
        let mut used: BTreeMap<EntityId, u32> = BTreeMap::new();
        let mut holes: BTreeMap<[u32; 2], &str> = BTreeMap::new();
        for f in &self.fixtures {
            let mark = f.mark.trim();
            let kind = table.fixture(f.fixture).ok_or_else(|| {
                invalid(format!(
                    "Fixture {mark} names a fixture type the table does not have"
                ))
            })?;
            let count = used.entry(f.fixture).or_default();
            *count += 1;
            if *count > kind.quantity {
                return Err(invalid(format!(
                    "The table has {} × {}; the setup uses more",
                    kind.quantity, kind.name
                )));
            }
            for hole in occupied_holes(table, kind, &f.position)
                .map_err(|m| invalid(format!("Fixture {mark}: {m}")))?
            {
                if let Some(other) = holes.insert(hole, mark) {
                    return Err(invalid(format!(
                        "Fixtures {other} and {mark} both use hole ({}, {})",
                        hole[0], hole[1]
                    )));
                }
            }
        }
        Ok(())
    }
    fn inputs(&self) -> Vec<Link> {
        let mut links = vec![Link::new(self.table, "table")];
        match &self.scope {
            SetupScope::Frame { frame } => links.push(Link::new(*frame, "scope")),
            SetupScope::Parts { parts } => links.extend(
                parts
                    .iter()
                    .enumerate()
                    .map(|(i, p)| Link::new(*p, format!("scope/{i}"))),
            ),
        }
        for f in &self.fixtures {
            if let Some(m) = f.member {
                links.push(Link::new(m, format!("fixture/{}/member", f.id)));
            }
            links.extend(
                f.welds
                    .iter()
                    .enumerate()
                    .map(|(i, w)| Link::new(*w, format!("fixture/{}/weld/{i}", f.id))),
            );
        }
        links
    }
    fn entity_data(&self) -> Result<EntityData, DocumentError> {
        self.validate()?;
        Ok(EntityData::Extension {
            definition: definition(FIXTURE_SETUP_KIND, self)?,
            inputs: self.inputs(),
        })
    }
}

/// The holes a fixture occupies; spacers occupy none.
pub fn occupied_holes(
    table: &FixtureTable,
    kind: &FixtureType,
    position: &FixturePosition,
) -> Result<Vec<[u32; 2]>, String> {
    let g = &table.grid;
    match (&kind.kind, position) {
        (FixtureKind::Spacer { .. }, FixturePosition::Free { .. }) => Ok(vec![]),
        (FixtureKind::Spacer { .. }, _) => {
            Err("a spacer is placed by its center, not in a hole".into())
        }
        (_, FixturePosition::Free { .. }) => Err("a peg sits in a table hole".into()),
        (FixtureKind::RoundPeg { .. }, FixturePosition::Hole { hole, quarter_turn }) => {
            if *quarter_turn {
                return Err("a round peg has no quarter turn".into());
            }
            if hole[0] >= g.holes[0] || hole[1] >= g.holes[1] {
                return Err(format!(
                    "hole ({}, {}) is not on the table",
                    hole[0], hole[1]
                ));
            }
            Ok(vec![*hole])
        }
        (
            FixtureKind::RectangularPeg { holes, .. },
            FixturePosition::Hole { hole, quarter_turn },
        ) => {
            let span = if *quarter_turn {
                [holes[1], holes[0]]
            } else {
                *holes
            };
            if hole[0] + span[0] > g.holes[0] || hole[1] + span[1] > g.holes[1] {
                return Err(format!(
                    "its {} × {} hole span from hole ({}, {}) runs off the grid",
                    span[0], span[1], hole[0], hole[1]
                ));
            }
            Ok((0..span[0])
                .flat_map(|i| (0..span[1]).map(move |j| [hole[0] + i, hole[1] + j]))
                .collect())
        }
    }
}

fn definition<T: Serialize>(type_id: &str, data: &T) -> Result<Definition, DocumentError> {
    Ok(Definition {
        type_id: type_id.into(),
        schema_version: 1,
        data: serde_json::to_value(data).map_err(|e| invalid(e.to_string()))?,
    })
}
fn of_kind<'a>(document: &'a Document, kind: &'a str) -> impl Iterator<Item = &'a Entity> {
    document.entities().filter(
        move |e| matches!(&e.data, EntityData::Extension { definition, .. } if definition.type_id == kind),
    )
}
pub fn fixture_tables(document: &Document) -> impl Iterator<Item = &Entity> {
    of_kind(document, FIXTURE_TABLE_KIND)
}
pub fn fixture_setups(document: &Document) -> impl Iterator<Item = &Entity> {
    of_kind(document, FIXTURE_SETUP_KIND)
}
fn extension<'a>(
    document: &'a Document,
    id: EntityId,
    kind: &str,
) -> Result<(&'a Definition, &'a [Link]), DocumentError> {
    match document.get(id).map(|e| &e.data) {
        Some(EntityData::Extension { definition, inputs }) if definition.type_id == kind => {
            if definition.schema_version != 1 {
                return Err(invalid(format!("Expected {kind} schema 1")));
            }
            Ok((definition, inputs))
        }
        Some(_) => Err(invalid(format!("{id} is not a {kind}"))),
        None => Err(DocumentError::Missing(id)),
    }
}
pub fn read_fixture_table(
    document: &Document,
    id: EntityId,
) -> Result<FixtureTable, DocumentError> {
    let (definition, _) = extension(document, id, FIXTURE_TABLE_KIND)?;
    let table: FixtureTable =
        serde_json::from_value(definition.data.clone()).map_err(|e| invalid(e.to_string()))?;
    table.validate()?;
    Ok(table)
}
pub fn read_fixture_setup(
    document: &Document,
    id: EntityId,
) -> Result<FixtureSetup, DocumentError> {
    let (definition, inputs) = extension(document, id, FIXTURE_SETUP_KIND)?;
    let setup: FixtureSetup =
        serde_json::from_value(definition.data.clone()).map_err(|e| invalid(e.to_string()))?;
    setup.validate()?;
    if inputs != setup.inputs().as_slice() {
        return Err(invalid("Fixture setup source and input links disagree"));
    }
    Ok(setup)
}

/// The member Parts a setup places, in document order.
pub fn setup_parts(
    document: &Document,
    setup: &FixtureSetup,
) -> Result<Vec<EntityId>, DocumentError> {
    match &setup.scope {
        SetupScope::Parts { parts } => Ok(parts.clone()),
        SetupScope::Frame { frame } => {
            super::read_frame(document, *frame)?;
            let features = super::frame_member_features(document, *frame);
            let mut parts = vec![];
            for (_, feature) in features {
                parts.push(super::read_member(document, feature)?.output.body);
            }
            Ok(parts)
        }
    }
}
fn check_references(document: &Document, setup: &FixtureSetup) -> Result<(), DocumentError> {
    if let Some(entity) = document.get(setup.table) {
        let table = read_fixture_table(document, setup.table)
            .map_err(|_| invalid(format!("{} is not a fixture table", entity.name)))?;
        setup.validate_on(&table)?;
    }
    let in_scope: Option<BTreeSet<EntityId>> = match &setup.scope {
        SetupScope::Frame { frame } => match document.get(*frame) {
            Some(_) => Some(setup_parts(document, setup)?.into_iter().collect()),
            None => None,
        },
        SetupScope::Parts { parts } => {
            for p in parts {
                if document.get(*p).is_some() && super::member_feature(document, *p).is_none() {
                    return Err(invalid("A fixture setup places weldment member Parts only"));
                }
            }
            Some(parts.iter().copied().collect())
        }
    };
    for f in &setup.fixtures {
        if let Some(m) = f.member
            && document.get(m).is_some()
            && in_scope.as_ref().is_some_and(|s| !s.contains(&m))
        {
            return Err(invalid(format!(
                "Fixture {} locates a Part that is not in its setup",
                f.mark.trim()
            )));
        }
        for w in &f.welds {
            if document.get(*w).is_some() {
                super::read_weld(document, *w).map_err(|_| {
                    invalid(format!(
                        "Fixture {} refers to something that is not a weld",
                        f.mark.trim()
                    ))
                })?;
            }
        }
    }
    Ok(())
}
pub(super) fn validate_document(document: &Document) -> Result<(), DocumentError> {
    for e in fixture_tables(document) {
        read_fixture_table(document, e.id)?;
    }
    for e in fixture_setups(document) {
        let setup = read_fixture_setup(document, e.id)?;
        check_references(document, &setup)?;
    }
    Ok(())
}

fn check_name(name: &str, what: &str) -> Result<(), CommandError> {
    if name.trim().is_empty() || name.len() > 1000 {
        return Err(error(format!("{what} name must contain 1–1000 bytes")));
    }
    Ok(())
}
fn upsert(
    session: &Session,
    id: Option<EntityId>,
    kind: &str,
    name: &str,
    data: EntityData,
) -> Result<(EntityId, Mutation), CommandError> {
    Ok(match id {
        Some(id) => {
            extension(session.document(), id, kind)?;
            let mut entity = session
                .document()
                .get(id)
                .cloned()
                .ok_or_else(|| error("The fixture record is missing"))?;
            entity.name = name.into();
            entity.data = data;
            (id, Mutation::Replace(entity))
        }
        None => {
            let entity = Entity::new(name, data);
            (entity.id, Mutation::Insert(entity))
        }
    })
}
/// Create a fixture table (`id` none) or replace one, keeping its identity.
/// Setups on the table must still fit the edited grid and inventory.
pub fn prepare_fixture_table(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    id: Option<EntityId>,
    name: &str,
    table: &FixtureTable,
) -> Result<(EntityId, Prepared), CommandError> {
    revision(session, expected_revision)?;
    check_name(name, "Fixture table")?;
    let (id, mutation) = upsert(session, id, FIXTURE_TABLE_KIND, name, table.entity_data()?)?;
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: if matches!(mutation, Mutation::Insert(_)) {
            "Add fixture table".into()
        } else {
            "Edit fixture table".into()
        },
        edits: vec![mutation],
    })?;
    Ok((id, prepared))
}
/// Create a fixture setup (`id` none) or replace one: frame placement and
/// placed fixtures, by hand or from the auto-solver.
pub fn prepare_fixture_setup(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    id: Option<EntityId>,
    name: &str,
    setup: &FixtureSetup,
) -> Result<(EntityId, Prepared), CommandError> {
    revision(session, expected_revision)?;
    check_name(name, "Fixture setup")?;
    let document = session.document();
    let table = read_fixture_table(document, setup.table)
        .map_err(|_| error("Choose a fixture table for the setup"))?;
    setup.validate_on(&table)?;
    match &setup.scope {
        SetupScope::Frame { frame } => {
            super::read_frame(document, *frame)
                .map_err(|_| error("Choose a weldment frame to place on the table"))?;
        }
        SetupScope::Parts { parts } => {
            for p in parts {
                if super::member_feature(document, *p).is_none() {
                    return Err(error("A fixture setup places weldment member Parts only"));
                }
            }
        }
    }
    for f in &setup.fixtures {
        if let Some(m) = f.member
            && document.get(m).is_none()
        {
            return Err(error(format!(
                "Fixture {} locates a missing Part",
                f.mark.trim()
            )));
        }
        for w in &f.welds {
            super::read_weld(document, *w).map_err(|_| {
                error(format!(
                    "Fixture {} refers to a missing weld",
                    f.mark.trim()
                ))
            })?;
        }
    }
    let (id, mutation) = upsert(session, id, FIXTURE_SETUP_KIND, name, setup.entity_data()?)?;
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: if matches!(mutation, Mutation::Insert(_)) {
            "Add fixture setup".into()
        } else {
            "Edit fixture setup".into()
        },
        edits: vec![mutation],
    })?;
    Ok((id, prepared))
}

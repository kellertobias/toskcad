//! Fixture-table tools (CAD-102): tables with hole grids and fixture
//! inventories, setups placing a welded frame on a table with fixtures
//! placed by hand or by the auto-solver, setup reports and fixture plans on
//! drawing pages. Positions are authored setup guidance; no distortion,
//! strength, clamping or fixture-safety analysis is made.
use super::{Request, ToolResult, commit, compile, id, revision_guard, snapshot};
use crate::{
    error::ToolError,
    host::{Host, with},
};
use multicad_core::{
    document::{Document, EntityId},
    model::{
        self, FixtureKind, FixturePosition, FixtureSetup, FixtureTable, FixtureType,
        FramePlacement, Outline, PlacedBy, PlacedFixture, SetupScope, TableGrid,
    },
};
use multicad_model::FixtureReport;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FixtureKindArg {
    /// A round peg in one hole.
    RoundPeg { outer_diameter_mm: f64 },
    /// A rectangular stop seated in `holes` (x by y, at least two), with
    /// its outside size along the same axes.
    RectangularPeg { holes: [u32; 2], size_mm: [f64; 2] },
    /// A distance block set between a peg and a member face; `length_mm`
    /// runs along the face.
    Spacer { thickness_mm: f64, length_mm: f64 },
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FixtureTypeArg {
    /// Keep this fixture type's ID when editing a table; omit for a new type.
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub kind: FixtureKindArg,
    /// Height above the table top.
    pub height_mm: f64,
    /// How many the table has.
    pub quantity: u32,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FixtureTableArgs {
    pub expected_revision: u64,
    /// Table ID to edit; omit to create one.
    #[serde(default)]
    pub table: Option<String>,
    pub name: String,
    /// Hole pitch along table x and y.
    pub pitch_mm: [f64; 2],
    pub hole_diameter_mm: f64,
    /// Holes along x and y.
    pub holes: [u32; 2],
    /// Hole (0, 0) from the table origin corner.
    pub first_hole_mm: [f64; 2],
    /// Table top size; the hole span plus the first-hole margin on both
    /// sides when omitted.
    #[serde(default)]
    pub size_mm: Option<[f64; 2]>,
    #[serde(default)]
    pub fixtures: Vec<FixtureTypeArg>,
    #[serde(default)]
    pub notes: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlacedFixtureArg {
    /// Keep this placed fixture's ID when editing; omit for a new one.
    #[serde(default)]
    pub id: Option<String>,
    /// Fixture ID shown on plans, unique in the setup, e.g. "F1".
    pub mark: String,
    /// Fixture type: its ID or name in the table inventory.
    pub fixture: String,
    /// Pegs: the hole (i, j), for a rectangular peg the lowest hole of its span.
    #[serde(default)]
    pub hole: Option<[u32; 2]>,
    /// Rectangular pegs: swap the span axes.
    #[serde(default)]
    pub quarter_turn: bool,
    /// Spacers: center in table coordinates.
    #[serde(default)]
    pub center_mm: Option<[f64; 2]>,
    /// Spacers: direction of the thickness, counterclockwise from table x.
    #[serde(default)]
    pub angle_deg: Option<f64>,
    /// Overrides the fixture type height.
    #[serde(default)]
    pub height_mm: Option<f64>,
    /// The member Part this fixture locates.
    #[serde(default)]
    pub member: Option<String>,
    /// Welds this fixture relates to, e.g. remove after a weld.
    #[serde(default)]
    pub welds: Vec<String>,
    #[serde(default)]
    pub notes: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FixtureSetupArgs {
    pub expected_revision: u64,
    /// Setup ID to edit; omit to create one.
    #[serde(default)]
    pub setup: Option<String>,
    pub name: String,
    pub table: String,
    /// A weldment frame to place (its plane lies on the table) ...
    #[serde(default)]
    pub frame: Option<String>,
    /// ... or weldment member Parts (world XY lies on the table).
    #[serde(default)]
    pub parts: Vec<String>,
    /// Where the base plane origin lands on the table.
    pub position_mm: [f64; 2],
    /// Turn about the table normal, counterclockwise.
    #[serde(default)]
    pub rotation_deg: f64,
    /// Turn the frame over about its x axis first.
    #[serde(default)]
    pub flip: bool,
    /// Height of the frame's lowest point above the table top.
    #[serde(default)]
    pub lift_mm: f64,
    /// Largest fixture-to-member gap that counts as contact (default 0.5 mm).
    #[serde(default)]
    pub contact_tolerance_mm: Option<f64>,
    #[serde(default)]
    pub notes: Option<String>,
    /// The complete list of placed fixtures (it replaces the setup's list).
    #[serde(default)]
    pub fixtures: Vec<PlacedFixtureArg>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FixtureReportArgs {
    pub setup: String,
}

fn stale(expected: u64, revision: u64) -> Result<(), ToolError> {
    if expected != revision {
        return Err(ToolError::new(
            "stale_revision",
            format!("Request is based on revision {expected}, but the document is at {revision}"),
        ));
    }
    Ok(())
}
fn kind(arg: &FixtureKindArg) -> FixtureKind {
    match *arg {
        FixtureKindArg::RoundPeg { outer_diameter_mm } => {
            FixtureKind::RoundPeg { outer_diameter_mm }
        }
        FixtureKindArg::RectangularPeg { holes, size_mm } => {
            FixtureKind::RectangularPeg { holes, size_mm }
        }
        FixtureKindArg::Spacer {
            thickness_mm,
            length_mm,
        } => FixtureKind::Spacer {
            thickness_mm,
            length_mm,
        },
    }
}
pub(super) fn set_fixture_table(
    host: &dyn Host,
    call: &Request,
    args: FixtureTableArgs,
) -> ToolResult {
    let table = FixtureTable {
        grid: TableGrid {
            pitch_mm: args.pitch_mm,
            hole_diameter_mm: args.hole_diameter_mm,
            holes: args.holes,
            first_hole_mm: args.first_hole_mm,
        },
        size_mm: args.size_mm,
        fixtures: args
            .fixtures
            .iter()
            .map(|f| {
                Ok(FixtureType {
                    id: f.id.as_deref().map(id).transpose()?.unwrap_or_default(),
                    name: f.name.clone(),
                    kind: kind(&f.kind),
                    height_mm: f.height_mm,
                    quantity: f.quantity,
                })
            })
            .collect::<Result<_, ToolError>>()?,
        notes: args.notes.clone().unwrap_or_default(),
    };
    let edit = args.table.as_deref().map(id).transpose()?;
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, args.expected_revision)?;
        let (table_id, prepared) = model::prepare_fixture_table(
            target.session(),
            args.expected_revision,
            call.actor.clone(),
            edit,
            &args.name,
            &table,
        )?;
        let revision = commit(target, &call, prepared)?;
        Ok(json!({
            "revision": revision,
            "table": table_id,
            "size_mm": table.size(),
            "fixtures": table.fixtures.iter().map(|f| json!({ "id": f.id, "name": f.name })).collect::<Vec<_>>(),
        }))
    })?
}

fn fixture_type(table: &FixtureTable, value: &str) -> Result<EntityId, ToolError> {
    if let Ok(i) = EntityId::parse(value)
        && table.fixture(i).is_some()
    {
        return Ok(i);
    }
    table
        .fixtures
        .iter()
        .find(|f| f.name.trim() == value.trim())
        .map(|f| f.id)
        .ok_or_else(|| ToolError::invalid(format!("The table has no fixture type {value}")))
}
fn placed(
    table: &FixtureTable,
    previous: Option<&FixtureSetup>,
    f: &PlacedFixtureArg,
) -> Result<PlacedFixture, ToolError> {
    let position = match (f.hole, f.center_mm) {
        (Some(hole), None) => FixturePosition::Hole {
            hole,
            quarter_turn: f.quarter_turn,
        },
        (None, Some(center_mm)) => FixturePosition::Free {
            center_mm,
            angle_deg: f.angle_deg.unwrap_or(0.),
        },
        _ => {
            return Err(ToolError::invalid(format!(
                "Give {} either a hole (pegs) or a center_mm (spacers)",
                f.mark
            )));
        }
    };
    let fixture_id = f.id.as_deref().map(id).transpose()?;
    let placed_by = fixture_id
        .and_then(|i| previous.and_then(|p| p.fixture(i)))
        .map_or(PlacedBy::Authored, |p| p.placed_by);
    Ok(PlacedFixture {
        id: fixture_id.unwrap_or_default(),
        mark: f.mark.clone(),
        fixture: fixture_type(table, &f.fixture)?,
        position,
        height_mm: f.height_mm,
        member: f.member.as_deref().map(id).transpose()?,
        welds: f.welds.iter().map(|w| id(w)).collect::<Result<_, _>>()?,
        notes: f.notes.clone().unwrap_or_default(),
        placed_by,
    })
}
/// Commit a setup after it evaluates against the current members.
pub(super) fn commit_setup(
    host: &dyn Host,
    call: &Request,
    revision: u64,
    edit: Option<EntityId>,
    name: String,
    setup: FixtureSetup,
) -> Result<(EntityId, u64, FixtureReport), ToolError> {
    let actor = call.actor.clone();
    let (setup_id, prepared) = with(host, move |target| {
        revision_guard(target, revision)?;
        Ok::<_, ToolError>(model::prepare_fixture_setup(
            target.session(),
            revision,
            actor,
            edit,
            &name,
            &setup,
        )?)
    })??;
    let model = compile(prepared.document(), revision, call)?;
    let report = model.fixture_report(prepared.document(), setup_id)?;
    let call = call.clone();
    let committed = with(host, move |target| commit(target, &call, prepared))??;
    Ok((setup_id, committed, report))
}
pub(super) fn set_fixture_setup(
    host: &dyn Host,
    call: &Request,
    args: FixtureSetupArgs,
) -> ToolResult {
    let (document, revision, _) = snapshot(host)?;
    stale(args.expected_revision, revision)?;
    let table_id = id(&args.table)?;
    let table = model::read_fixture_table(&document, table_id).map_err(ToolError::from)?;
    let edit = args.setup.as_deref().map(id).transpose()?;
    let previous = edit
        .map(|s| model::read_fixture_setup(&document, s))
        .transpose()
        .map_err(ToolError::from)?;
    let scope = match (&args.frame, args.parts.is_empty()) {
        (Some(frame), true) => SetupScope::Frame { frame: id(frame)? },
        (None, false) => SetupScope::Parts {
            parts: args.parts.iter().map(|p| id(p)).collect::<Result<_, _>>()?,
        },
        _ => return Err(ToolError::invalid("Give exactly one of frame or parts")),
    };
    let setup = FixtureSetup {
        table: table_id,
        scope,
        placement: FramePlacement {
            position_mm: args.position_mm,
            rotation_deg: args.rotation_deg,
            flip: args.flip,
            lift_mm: args.lift_mm,
        },
        fixtures: args
            .fixtures
            .iter()
            .map(|f| placed(&table, previous.as_ref(), f))
            .collect::<Result<_, _>>()?,
        contact_tolerance_mm: args
            .contact_tolerance_mm
            .unwrap_or(model::DEFAULT_CONTACT_TOLERANCE_MM),
        notes: args.notes.clone().unwrap_or_default(),
    };
    let (setup_id, committed, report) =
        commit_setup(host, call, revision, edit, args.name.clone(), setup)?;
    let mut out = report_json(&document, &report);
    out["revision"] = json!(committed);
    out["setup"] = json!(setup_id);
    Ok(out)
}

fn outline_json(o: &Outline) -> Value {
    match o {
        Outline::Circle { center, radius_mm } => {
            json!({ "circle": { "center_mm": center, "radius_mm": radius_mm } })
        }
        Outline::Polygon(p) => json!({ "polygon_mm": p }),
    }
}
pub(super) fn report_json(document: &Document, r: &FixtureReport) -> Value {
    let name = |i: EntityId| document.get(i).map(|e| e.name.clone()).unwrap_or_default();
    let weld_mark = |i: EntityId| {
        r.welds
            .iter()
            .find(|w| w.weld == i)
            .map_or_else(|| name(i), |w| w.mark.clone())
    };
    let o = &r.analysis.objective;
    json!({
        "scope": r.guidance,
        "setup_name": r.setup_name,
        "table": r.setup.table,
        "table_name": r.table_name,
        "table_size_mm": r.table.size(),
        "members": r.members.iter().map(|m| json!({
            "part": m.part, "name": m.name, "outline_mm": m.outline, "axis": m.axis,
            "length_mm": m.length_mm, "z_mm": m.z_mm, "exact_outline": m.exact,
        })).collect::<Vec<_>>(),
        "fixtures": r.setup.fixtures.iter().zip(&r.analysis.fixtures).map(|(f, a)| {
            let kind = r.table.fixture(f.fixture);
            json!({
                "id": f.id, "mark": f.mark, "fixture": f.fixture,
                "fixture_name": kind.map(|k| k.name.clone()),
                "hole": match f.position { FixturePosition::Hole { hole, .. } => Some(hole), _ => None },
                "quarter_turn": matches!(f.position, FixturePosition::Hole { quarter_turn: true, .. }),
                "center_mm": a.outline.center(), "outline": outline_json(&a.outline),
                "height_mm": a.height_mm,
                "member": f.member, "member_name": f.member.map(name),
                "welds": f.welds, "weld_marks": f.welds.iter().map(|w| weld_mark(*w)).collect::<Vec<_>>(),
                "notes": f.notes,
                "placed_by": match f.placed_by { PlacedBy::Authored => "authored", PlacedBy::Solver => "solver" },
                "contacts": a.contacts.iter().map(|c| json!({
                    "part": c.part, "name": name(c.part), "gap_mm": c.gap_mm,
                    "station_mm": c.station_mm, "direction": c.direction,
                })).collect::<Vec<_>>(),
            })
        }).collect::<Vec<_>>(),
        "welds": r.welds.iter().map(|w| json!({
            "weld": w.weld, "mark": w.mark, "step": w.step, "step_note": w.step_note,
            "position_mm": w.position_mm,
        })).collect::<Vec<_>>(),
        "objective": {
            "missing_contacts": o.missing_contacts,
            "contacts_per_member": model::CONTACTS_PER_MEMBER,
            "spread": o.spread.iter().map(|(p, s)| json!({ "part": p, "name": name(*p), "ratio": s })).collect::<Vec<_>>(),
            "total_spread": o.total_spread(),
            "total_gap_mm": o.total_gap_mm,
            "fixtures_used": o.fixtures_used,
        },
        "findings": r.findings.iter().chain(&r.analysis.findings).collect::<Vec<_>>(),
    })
}
pub(super) fn fixture_report(
    host: &dyn Host,
    call: &Request,
    args: FixtureReportArgs,
) -> ToolResult {
    let (document, revision, _) = snapshot(host)?;
    let model = compile(&document, revision, call)?;
    let report = model.fixture_report(&document, id(&args.setup)?)?;
    let mut out = report_json(&document, &report);
    out["revision"] = json!(revision);
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FixturePlanArgs {
    pub expected_revision: u64,
    /// Drawing document holding the page.
    pub drawing: String,
    pub page: String,
    pub setup: String,
    /// Paper position of the table origin (lower-left table corner; table
    /// y runs up the page), in millimeters.
    pub origin_mm: [f64; 2],
    /// Paper millimeters per table millimeter (0.1 for 1:10); the page
    /// scale when omitted.
    #[serde(default)]
    pub scale: Option<f64>,
    /// Top-left paper position of the fixture location table.
    pub table_mm: [f64; 2],
}
pub(super) fn place_fixture_plan(
    host: &dyn Host,
    call: &Request,
    args: FixturePlanArgs,
) -> ToolResult {
    use multicad_core::drawings::{self, PageAction};
    let (document, revision, _) = snapshot(host)?;
    stale(args.expected_revision, revision)?;
    let (book_id, page_id, setup_id) = (id(&args.drawing)?, id(&args.page)?, id(&args.setup)?);
    let book = drawings::read(&document, book_id).map_err(ToolError::from)?;
    let mut page = book
        .pages
        .iter()
        .find(|p| p.id == page_id)
        .cloned()
        .ok_or_else(|| ToolError::invalid("The page is not in this drawing"))?;
    let model = compile(&document, revision, call)?;
    let report = model.fixture_report(&document, setup_id)?;
    let scale = args.scale.unwrap_or_else(|| {
        let s = page.settings.scale;
        f64::from(s.numerator) / f64::from(s.denominator)
    });
    let placed = multicad_model::fixture_plan_annotations(
        &document,
        &report,
        multicad_model::PlanPlacement {
            origin_mm: args.origin_mm,
            scale,
            table_mm: args.table_mm,
        },
    )
    .map_err(ToolError::invalid)?;
    // This setup's earlier plan is replaced; other content stays.
    page.annotations
        .retain(|a| !multicad_model::is_fixture_plan_annotation(setup_id, a.id));
    let count = placed.len();
    page.annotations.extend(placed);
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, revision)?;
        let prepared = drawings::prepare(
            target.session(),
            revision,
            call.actor.clone(),
            book_id,
            PageAction::Replace(page),
        )
        .map_err(ToolError::from)?;
        let revision = commit(target, &call, prepared)?;
        Ok(json!({
            "revision": revision, "annotations": count, "scale": scale,
            "scope": model::SETUP_GUIDANCE,
        }))
    })?
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SolveFixturesArgs {
    pub expected_revision: u64,
    pub setup: String,
    /// Replace fixtures the solver placed before (default true); authored
    /// fixtures always stay.
    #[serde(default)]
    pub replace_solved: Option<bool>,
    /// Only report the solution without changing the setup (default false).
    #[serde(default)]
    pub preview: bool,
}
pub(super) fn solve_fixtures(
    host: &dyn Host,
    call: &Request,
    args: SolveFixturesArgs,
) -> ToolResult {
    let (document, revision, _) = snapshot(host)?;
    stale(args.expected_revision, revision)?;
    let setup_id = id(&args.setup)?;
    let model = compile(&document, revision, call)?;
    let solved =
        model.solve_fixture_setup(&document, setup_id, args.replace_solved.unwrap_or(true))?;
    let objective = &solved.objective;
    let mut out = json!({
        "objective_definition": "Lexicographic: hard constraints (real holes, one peg per hole, inventory, on the table, no overlaps with members or fixtures); then fewest locating contacts missing for two per member; then most contact spread along members; then least remaining gap; then fewest fixtures. The frame placement is not moved.",
        "added": solved.added,
        "missing_contacts": objective.missing_contacts,
        "total_spread": objective.total_spread(),
        "total_gap_mm": objective.total_gap_mm,
        "fixtures_used": objective.fixtures_used,
        "findings": solved.findings,
        "scope": model::SETUP_GUIDANCE,
    });
    if args.preview {
        out["revision"] = json!(revision);
        out["fixtures"] = json!(solved.fixtures.iter().map(|f| json!({
            "id": f.id, "mark": f.mark, "fixture": f.fixture,
            "position": serde_json::to_value(&f.position).unwrap_or(Value::Null),
            "member": f.member,
            "placed_by": match f.placed_by { PlacedBy::Authored => "authored", PlacedBy::Solver => "solver" },
        })).collect::<Vec<_>>());
        return Ok(out);
    }
    let mut setup = model::read_fixture_setup(&document, setup_id).map_err(ToolError::from)?;
    setup.fixtures = solved.fixtures;
    let name = document
        .get(setup_id)
        .map(|e| e.name.clone())
        .unwrap_or_default();
    let (_, committed, report) = commit_setup(host, call, revision, Some(setup_id), name, setup)?;
    let report = report_json(&document, &report);
    out["revision"] = json!(committed);
    out["setup"] = json!(setup_id);
    out["fixtures"] = report["fixtures"].clone();
    Ok(out)
}

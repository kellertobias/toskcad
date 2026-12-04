//! Weldment tools over the shared member API. Each mutation builds every
//! member natively before it commits one transaction; cut records measure
//! the evaluated solids.
use super::{Quantity, Request, ToolResult, commit, compile, id, revision_guard, snapshot};
use crate::{
    error::ToolError,
    host::{Host, with},
};
use multicad_core::{
    commands::Prepared,
    constraint_sketch::Dimension,
    document::{Document, Entity, EntityData, EntityId},
    materials::{self, LibraryDefinition, ProfileShape, Stock, StockKind},
    model::{
        self, AxisAnchor, BodyOutput, ConnectionDefinition, ConnectionKind, MemberDefinition,
        MemberPath, MemberRequest, SequenceDefinition, SequenceStep, WeldDefinition, angle,
    },
    parameters::EvaluatedParameters,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProfileShapeArg {
    Rectangular,
    Round,
    Angle,
    /// A custom cross-section drawn with `section` or given as `section_sketch`.
    Sketch,
    /// Channel (U/C): web of `web_mm` along the height, flanges of `wall_mm`.
    Channel,
    /// T section: a flange of `wall_mm` across the width, a centred web below.
    Tee,
    /// I/H beam: flanges of `wall_mm` at both ends, a centred web between.
    Beam,
}
impl ProfileShapeArg {
    fn has_web(self) -> bool {
        matches!(self, Self::Channel | Self::Tee | Self::Beam)
    }
}
/// One element of a custom profile section, in section-plane millimeters.
/// Endpoints at the same coordinates join; together the elements must
/// enclose one closed outline, optionally with holes.
#[derive(Clone, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SectionShapeArg {
    Rectangle {
        corner_mm: [f64; 2],
        opposite_mm: [f64; 2],
    },
    Circle {
        center_mm: [f64; 2],
        radius_mm: f64,
    },
    /// A closed polygon; do not repeat the first vertex.
    Polygon {
        vertices_mm: Vec<[f64; 2]>,
    },
    Line {
        start_mm: [f64; 2],
        end_mm: [f64; 2],
    },
    /// A circular arc from start to end about center (counterclockwise
    /// unless `clockwise`); start and end must be equally far from center.
    Arc {
        center_mm: [f64; 2],
        start_mm: [f64; 2],
        end_mm: [f64; 2],
        #[serde(default)]
        clockwise: bool,
    },
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditProfileSectionArgs {
    pub expected_revision: u64,
    /// Sketch-based profile stock to change.
    pub stock: String,
    /// Replace the section with these drawn elements.
    #[serde(default)]
    pub section: Option<Vec<SectionShapeArg>>,
    /// Replace the section with this canonical constraint sketch (points,
    /// curves, constraints with literal dimensions), e.g. the stock's stored
    /// `section.sketch` with a changed dimension value. It is re-solved.
    #[serde(default)]
    pub section_sketch: Option<Value>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileStockArgs {
    pub expected_revision: u64,
    /// Stock name, also used as its designation, e.g. "SHS 40×40×2".
    pub name: String,
    /// Existing Material entity. Omit to create a new Material named `material_name`.
    #[serde(default)]
    pub material: Option<String>,
    #[serde(default)]
    pub material_name: Option<String>,
    /// rectangular (SHS/RHS tube or flat bar), round (CHS tube or round bar),
    /// angle, channel, tee, beam (I/H), or sketch (a custom section from
    /// `section` or `section_sketch`).
    pub shape: ProfileShapeArg,
    /// Section width; for round stock the outside diameter. Derived from the
    /// section for sketch stock.
    #[serde(default)]
    pub width_mm: Option<f64>,
    /// Section height; for round stock equal to the width. Derived from the
    /// section for sketch stock.
    #[serde(default)]
    pub height_mm: Option<f64>,
    /// Sketch stock: the drawn section elements.
    #[serde(default)]
    pub section: Option<Vec<SectionShapeArg>>,
    /// Sketch stock: a canonical constraint sketch instead of `section`.
    #[serde(default)]
    pub section_sketch: Option<Value>,
    /// Tube wall or angle leg thickness. Omit for a solid bar; required for an
    /// angle. For channel, tee and beam: the flange thickness (required).
    #[serde(default)]
    pub wall_mm: Option<f64>,
    /// Channel, tee and beam only: the web thickness (required for them).
    #[serde(default)]
    pub web_mm: Option<f64>,
    /// Bar length the stock is supplied in (default 6000).
    #[serde(default)]
    pub bar_length_mm: Option<f64>,
    /// Rectangular stock only: outside corner radius, above 0 and at most
    /// half the smaller side. A tube's inside radius is this radius less the
    /// wall (sharp when not positive). Omit for sharp corners.
    #[serde(default)]
    pub corner_radius_mm: Option<f64>,
    /// Channel and beam only: a standard EN 10365 size such as "IPE 200",
    /// "HE 200 A" (or "HEA 200"), "HE 300 B", "UPE 100" or "UPN 100" (see
    /// `list_standard_sections`). It fills every dimension, the root and toe
    /// radii and the designation from the table; omit width_mm, height_mm,
    /// wall_mm and web_mm or give the same values.
    #[serde(default)]
    pub standard_size: Option<String>,
    /// Saw kerf per cut for bar nesting, 0 to under the bar length. Omit
    /// for the 3 mm default.
    #[serde(default)]
    pub saw_kerf_mm: Option<f64>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StandardSectionsArgs {
    /// Only sizes of this shape (channel or beam); omit for every size.
    #[serde(default)]
    pub shape: Option<ProfileShapeArg>,
}
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnchorArg {
    Min,
    Center,
    Max,
}
impl From<AnchorArg> for AxisAnchor {
    fn from(a: AnchorArg) -> Self {
        match a {
            AnchorArg::Min => Self::Min,
            AnchorArg::Center => Self::Center,
            AnchorArg::Max => Self::Max,
        }
    }
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SegmentArg {
    pub name: String,
    pub start_mm: [f64; 3],
    pub end_mm: [f64; 3],
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MembersArgs {
    pub expected_revision: u64,
    /// Profile stock for every new member.
    pub stock: String,
    /// Sketch whose solid lines become members (one Part per line).
    #[serde(default)]
    pub sketch: Option<String>,
    /// Only these lines of the sketch (default: every solid line).
    #[serde(default)]
    pub lines: Option<Vec<String>>,
    /// Sketch members are named "<name_prefix> N" (default "Member").
    #[serde(default)]
    pub name_prefix: Option<String>,
    /// Explicit point-pair members instead of a sketch.
    #[serde(default)]
    pub segments: Option<Vec<SegmentArg>>,
    /// Which point of the section lies on the path across its width (default center).
    #[serde(default)]
    pub anchor_x: Option<AnchorArg>,
    /// ... and across its height (default center).
    #[serde(default)]
    pub anchor_y: Option<AnchorArg>,
    /// Section rotation about the member axis in degrees (default 0).
    #[serde(default)]
    pub rotation_deg: Option<f64>,
    /// Extra length beyond each path start / end; negative trims.
    #[serde(default)]
    pub extend_start: Option<Quantity>,
    #[serde(default)]
    pub extend_end: Option<Quantity>,
    /// Hold the new members in a model group with this name.
    #[serde(default)]
    pub group: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditMemberArgs {
    pub expected_revision: u64,
    /// Member Part or member feature ID.
    pub member: String,
    #[serde(default)]
    pub stock: Option<String>,
    /// New point-pair path (replaces a sketch-line path too).
    #[serde(default)]
    pub start_mm: Option<[f64; 3]>,
    #[serde(default)]
    pub end_mm: Option<[f64; 3]>,
    #[serde(default)]
    pub anchor_x: Option<AnchorArg>,
    #[serde(default)]
    pub anchor_y: Option<AnchorArg>,
    #[serde(default)]
    pub rotation_deg: Option<f64>,
    #[serde(default)]
    pub extend_start: Option<Quantity>,
    #[serde(default)]
    pub extend_end: Option<Quantity>,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionKindArg {
    Miter,
    Butt,
    Cope,
    Overlap,
    Notch,
    TabSlot,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectArgs {
    pub expected_revision: u64,
    /// Connection ID to edit; omit to create a new connection.
    #[serde(default)]
    pub connection: Option<String>,
    /// Name of a new connection.
    #[serde(default)]
    pub name: Option<String>,
    /// miter (both members end at the joint, cut on the bisector plane), butt (first ends square against a flat face of the second, which continues) cope (first is fitted to the actual outside of the second), overlap (both square ends run past each other to the partner's far side, side by side) tab_slot (the first, a rectangular tube, ends on a face of the second with two tabs through slots in its wall; the gap is the slot clearance) or notch (the first, an angle or channel, runs on with its outside leg while its other leg is removed over the second's width; the second ends on the inside of that leg).
    pub kind: ConnectionKindArg,
    /// Member Parts (or member features): miter either order; butt terminating then continuing; cope branch then receiving; overlap either order; notch notched then butting; tab_slot tabbed then slotted.
    pub members: [String; 2],
    /// Clearance between the cut end and the face it meets (default 0).
    #[serde(default)]
    pub gap: Option<Quantity>,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeldSymbolArg {
    Fillet,
    SquareGroove,
    VGroove,
    BevelGroove,
    Plug,
    Spot,
    Seam,
}
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeldSideArg {
    Arrow,
    Other,
    Both,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldArgs {
    pub expected_revision: u64,
    /// Weld ID to edit; omit to add a weld.
    #[serde(default)]
    pub weld: Option<String>,
    /// The member connection the weld joins.
    pub connection: String,
    /// Weld mark shown on drawings and schedules, unique in the document, e.g. "W1".
    pub mark: String,
    pub symbol: WeldSymbolArg,
    /// Arrow side (default), other side or both.
    #[serde(default)]
    pub side: Option<WeldSideArg>,
    /// Authored size, e.g. the fillet leg.
    #[serde(default)]
    pub size: Option<Quantity>,
    /// Authored weld length; omit for the full joint.
    #[serde(default)]
    pub length: Option<Quantity>,
    #[serde(default)]
    pub all_around: bool,
    /// Made on site.
    #[serde(default)]
    pub field: bool,
    /// Process annotation, e.g. "135 MAG".
    #[serde(default)]
    pub process: Option<String>,
    /// Access, position and orientation notes.
    #[serde(default)]
    pub notes: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StepArg {
    pub weld: String,
    #[serde(default)]
    pub note: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SequenceArgs {
    pub expected_revision: u64,
    /// Sequence ID to replace (e.g. to reorder); omit to create one.
    #[serde(default)]
    pub sequence: Option<String>,
    /// Name of a new sequence.
    #[serde(default)]
    pub name: Option<String>,
    /// Welds in the order they are to be made.
    pub steps: Vec<StepArg>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldPlanArgs {
    pub expected_revision: u64,
    /// Drawing document holding the page.
    pub drawing: String,
    pub page: String,
    /// View on that page the weld symbols point into.
    pub view: String,
    /// Top-left paper position of the sequence table, in millimeters.
    pub table_mm: [f64; 2],
    /// Remove weld symbols with the current marks and earlier weld sequence
    /// tables from the page first (default true).
    #[serde(default)]
    pub replace: Option<bool>,
}

fn q(q: &Quantity, d: &Document, e: &EvaluatedParameters) -> Result<Dimension, ToolError> {
    Ok(q.dimension(d, e)?.0)
}
fn opt(
    v: &Option<Quantity>,
    d: &Document,
    e: &EvaluatedParameters,
) -> Result<Option<Dimension>, ToolError> {
    v.as_ref().map(|v| q(v, d, e)).transpose()
}
fn stale(expected: u64, revision: u64) -> Result<(), ToolError> {
    if expected != revision {
        return Err(ToolError::new(
            "stale_revision",
            format!("Request is based on revision {expected}, but the document is at {revision}"),
        )
        .at_revision(revision));
    }
    Ok(())
}
/// Build every member natively, then commit.
fn finish(
    host: &dyn Host,
    call: &Request,
    prepared: Prepared,
    revision: u64,
    mut out: Value,
) -> ToolResult {
    let model = compile(prepared.document(), revision, call)?;
    let records = model.member_cut_list(prepared.document())?;
    let call = call.clone();
    let committed = with(host, move |target| commit(target, &call, prepared))??;
    out["revision"] = json!(committed);
    out["members"] = json!(records.len());
    Ok(out)
}
/// The member feature for a Part or feature ID.
fn member_id(document: &Document, value: &str) -> Result<EntityId, ToolError> {
    let id = id(value)?;
    if model::members(document).any(|e| e.id == id) {
        return Ok(id);
    }
    model::member_feature(document, id)
        .ok_or_else(|| ToolError::invalid(format!("{value} is not a weldment member")))
}

pub(super) fn create_profile_stock(
    host: &dyn Host,
    call: &Request,
    args: ProfileStockArgs,
) -> ToolResult {
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, args.expected_revision)?;
        let session = target.session();
        let mut entities = vec![];
        let material = match (&args.material, &args.material_name) {
            (Some(m), None) => id(m)?,
            (None, Some(name)) => {
                let m = Entity::new(
                    name.clone(),
                    EntityData::Material {
                        density_kg_m3: None,
                        color_rgba: [120, 124, 130, 255],
                        section_hatch: None,
                    },
                );
                let id = m.id;
                entities.push(m);
                id
            }
            _ => {
                return Err(ToolError::invalid(
                    "Give exactly one of material or material_name",
                ));
            }
        };
        let specification = if matches!(args.shape, ProfileShapeArg::Sketch) {
            if args.corner_radius_mm.is_some() {
                return Err(ToolError::invalid(
                    "Sketch stock has no corner_radius_mm; draw the arcs in the section instead",
                ));
            }
            if args.web_mm.is_some() {
                return Err(ToolError::invalid(
                    "Sketch stock has no web_mm; draw the section instead",
                ));
            }
            if args.wall_mm.is_some() {
                return Err(ToolError::invalid(
                    "Sketch stock has no wall_mm; draw holes in the section instead",
                ));
            }
            let solved = section_sketch(args.section.as_deref(), args.section_sketch.as_ref())?;
            let [w, h] = solved.section.size_mm;
            for (given, derived, name) in [
                (args.width_mm, w, "width_mm"),
                (args.height_mm, h, "height_mm"),
            ] {
                if given.is_some_and(|g| {
                    (g - derived).abs() > materials::SKETCH_PROFILE_SIZE_TOLERANCE_MM
                }) {
                    return Err(ToolError::invalid(format!(
                        "{name} is derived from the section ({derived} mm); omit it or give the same value"
                    )));
                }
            }
            sketch_spec(
                args.name.clone(),
                args.bar_length_mm.unwrap_or(6000.),
                args.saw_kerf_mm,
                solved,
            )
        } else {
            if args.section.is_some() || args.section_sketch.is_some() {
                return Err(ToolError::invalid(
                    "section and section_sketch need shape \"sketch\"",
                ));
            }
            if let Some(size) = &args.standard_size {
                standard_spec(&args, size)?
            } else {
                let (Some(width_mm), Some(height_mm)) = (args.width_mm, args.height_mm) else {
                    return Err(ToolError::invalid(
                        "Give width_mm and height_mm for rectangular, round, angle, channel, tee and beam stock",
                    ));
                };
                StockKind::Profile {
                    designation: args.name.clone(),
                    length_mm: args.bar_length_mm.unwrap_or(6000.),
                    width_mm,
                    height_mm,
                    wall_mm: args.wall_mm,
                    shape: match args.shape {
                        ProfileShapeArg::Rectangular => ProfileShape::Rectangular,
                        ProfileShapeArg::Round => ProfileShape::Round,
                        ProfileShapeArg::Angle | ProfileShapeArg::Sketch => ProfileShape::Angle,
                        ProfileShapeArg::Channel => ProfileShape::Channel,
                        ProfileShapeArg::Tee => ProfileShape::Tee,
                        ProfileShapeArg::Beam => ProfileShape::Beam,
                    },
                    section: None,
                    corner_radius_mm: args.corner_radius_mm,
                    web_mm: args.web_mm,
                    standard_size: None,
                    saw_kerf_mm: args.saw_kerf_mm,
                }
            }
        };
        let stock = LibraryDefinition::Stock(Stock {
            material,
            paneling: None,
            specification,
        })
        .entity(EntityId::new(), args.name.clone())
        .map_err(|e| {
            if matches!(args.shape, ProfileShapeArg::Sketch) {
                ToolError::invalid(format!("Invalid sketch profile stock: {e}"))
            } else if args.shape.has_web() || args.web_mm.is_some() {
                ToolError::invalid(format!("Invalid profile stock: {e}"))
            } else {
                ToolError::invalid(
                    "Invalid profile stock: sizes must be positive, round stock needs width = height, an angle needs wall_mm, and twice the wall must fit the section",
                )
            }
        })?;
        let stock_id = stock.id;
        entities.push(stock);
        let prepared = materials::prepare_library(
            session,
            args.expected_revision,
            call.actor.clone(),
            &entities,
        )?;
        let revision = commit(target, &call, prepared)?;
        let mut result = json!({ "revision": revision, "stock": stock_id, "material": material });
        if let Some(row) = args
            .standard_size
            .as_deref()
            .and_then(materials::table_size)
        {
            result["standard_size"] = json!(row.designation);
        }
        Ok(result)
    })?
}

/// The specification of a standard-size stock: the table row, checked
/// against any dimensions also given.
fn standard_spec(args: &ProfileStockArgs, size: &str) -> Result<StockKind, ToolError> {
    let row = materials::table_size(size).ok_or_else(|| {
        ToolError::invalid(format!(
            "\"{size}\" is not a standard size; list_standard_sections lists the IPE, HE A, HE B, UPE and UPN sizes"
        ))
    })?;
    let shape = match args.shape {
        ProfileShapeArg::Channel => ProfileShape::Channel,
        ProfileShapeArg::Beam => ProfileShape::Beam,
        _ => ProfileShape::Rectangular,
    };
    if shape != row.series.shape() {
        return Err(ToolError::invalid(format!(
            "{} is {} section; give shape \"{}\"",
            row.designation,
            row.series.shape().open_section_name().unwrap_or("another"),
            if row.series.shape() == ProfileShape::Beam {
                "beam"
            } else {
                "channel"
            }
        )));
    }
    if args.corner_radius_mm.is_some() {
        return Err(ToolError::invalid(
            "Standard sizes have their own root radii; omit corner_radius_mm",
        ));
    }
    for (given, table, name) in [
        (args.width_mm, row.width_mm, "width_mm"),
        (args.height_mm, row.height_mm, "height_mm"),
        (args.wall_mm, row.flange_mm, "wall_mm"),
        (args.web_mm, row.web_mm, "web_mm"),
    ] {
        if given.is_some_and(|g| g != table) {
            return Err(ToolError::invalid(format!(
                "{name} of {} is {table} mm; omit it or give the same value",
                row.designation
            )));
        }
    }
    let mut specification = row.specification(args.bar_length_mm.unwrap_or(6000.));
    if let StockKind::Profile { saw_kerf_mm, .. } = &mut specification {
        *saw_kerf_mm = args.saw_kerf_mm;
    }
    Ok(specification)
}

pub(super) fn list_standard_sections(
    _host: &dyn Host,
    _call: &Request,
    args: StandardSectionsArgs,
) -> ToolResult {
    let shape = match args.shape {
        None => None,
        Some(ProfileShapeArg::Channel) => Some(ProfileShape::Channel),
        Some(ProfileShapeArg::Beam) => Some(ProfileShape::Beam),
        Some(_) => {
            return Err(ToolError::invalid(
                "Standard sizes exist for shape channel (UPE, UPN) and beam (IPE, HE A, HE B)",
            ));
        }
    };
    let sizes: Vec<Value> = materials::table_sizes()
        .iter()
        .filter(|row| shape.is_none_or(|shape| row.series.shape() == shape))
        .map(|row| {
            json!({
                "designation": row.designation,
                "series": row.series.code(),
                "description": materials::profile_description(&row.specification(6000.)),
                "shape": if row.series.shape() == ProfileShape::Beam { "beam" } else { "channel" },
                "height_mm": row.height_mm,
                "width_mm": row.width_mm,
                "web_mm": row.web_mm,
                "flange_mm": row.flange_mm,
                "root_radius_mm": row.root_radius_mm,
                "toe_radius_mm": row.toe_radius_mm,
                "flange_taper_percent": row.taper().map(|t| t.slope * 100.),
                "tabulated_area_cm2": row.area_cm2,
                "source": row.source.name,
                "source_url": row.source.url,
            })
        })
        .collect();
    Ok(json!({ "sizes": sizes }))
}

pub(super) fn create_members(host: &dyn Host, call: &Request, args: MembersArgs) -> ToolResult {
    let (document, revision, evaluated) = snapshot(host)?;
    stale(args.expected_revision, revision)?;
    let (d, e) = (&document, &evaluated);
    let template = MemberDefinition {
        output: BodyOutput {
            body: EntityId::new(),
        },
        stock: id(&args.stock)?,
        path: MemberPath::Points {
            start: [0.; 3].map(model::length),
            end: [1., 0., 0.].map(model::length),
        },
        anchor: [
            args.anchor_x.map_or(AxisAnchor::Center, Into::into),
            args.anchor_y.map_or(AxisAnchor::Center, Into::into),
        ],
        rotation: args.rotation_deg.map(angle),
        extend_start: opt(&args.extend_start, d, e)?,
        extend_end: opt(&args.extend_end, d, e)?,
    };
    let requests = match (&args.sketch, &args.segments) {
        (Some(sketch), None) => {
            let sketch = id(sketch)?;
            let prefix = args.name_prefix.as_deref().unwrap_or("Member");
            let mut requests = model::frame_member_requests(d, sketch, prefix, &template)?;
            if let Some(lines) = &args.lines {
                let wanted = lines.iter().map(|l| id(l)).collect::<Result<Vec<_>, _>>()?;
                for line in &wanted {
                    model::check_sketch_line(d, sketch, *line)?;
                }
                requests.retain(|r| {
                    matches!(r.member.path, MemberPath::SketchLine { line, .. } if wanted.contains(&line))
                });
            }
            requests
        }
        (None, Some(segments)) => segments
            .iter()
            .map(|s| {
                MemberRequest::new(
                    s.name.clone(),
                    MemberDefinition {
                        path: MemberPath::Points {
                            start: s.start_mm.map(model::length),
                            end: s.end_mm.map(model::length),
                        },
                        ..template.clone()
                    },
                )
            })
            .collect(),
        _ => {
            return Err(ToolError::invalid("Give exactly one of sketch or segments"));
        }
    };
    let out = json!({
        "parts": requests.iter().map(|r| json!({
            "name": r.name, "part": r.body, "feature": r.feature,
            "line": match r.member.path { MemberPath::SketchLine { line, .. } => Some(line), _ => None },
        })).collect::<Vec<_>>(),
    });
    let group = args.group.clone();
    let call_owned = call.clone();
    let prepared = with(host, move |target| {
        revision_guard(target, revision)?;
        Ok::<_, ToolError>(
            model::prepare_members(
                target.session(),
                revision,
                call_owned.actor.clone(),
                &requests,
                group.as_deref(),
            )?
            .prepared,
        )
    })??;
    finish(host, call, prepared, revision, out)
}

pub(super) fn edit_member(host: &dyn Host, call: &Request, args: EditMemberArgs) -> ToolResult {
    let (document, revision, evaluated) = snapshot(host)?;
    stale(args.expected_revision, revision)?;
    let (d, e) = (&document, &evaluated);
    let feature = member_id(d, &args.member)?;
    let mut member = model::read_member(d, feature).map_err(ToolError::from)?;
    if let Some(stock) = &args.stock {
        member.stock = id(stock)?;
    }
    match (args.start_mm, args.end_mm) {
        (Some(start), Some(end)) => {
            member.path = MemberPath::Points {
                start: start.map(model::length),
                end: end.map(model::length),
            }
        }
        (None, None) => {}
        _ => return Err(ToolError::invalid("Give both start_mm and end_mm")),
    }
    if let Some(a) = args.anchor_x {
        member.anchor[0] = a.into();
    }
    if let Some(a) = args.anchor_y {
        member.anchor[1] = a.into();
    }
    if let Some(r) = args.rotation_deg {
        member.rotation = Some(angle(r));
    }
    if args.extend_start.is_some() {
        member.extend_start = opt(&args.extend_start, d, e)?;
    }
    if args.extend_end.is_some() {
        member.extend_end = opt(&args.extend_end, d, e)?;
    }
    let out = json!({ "part": member.output.body, "feature": feature });
    let call_owned = call.clone();
    let prepared = with(host, move |target| {
        revision_guard(target, revision)?;
        Ok::<_, ToolError>(
            model::prepare_member_edit(
                target.session(),
                revision,
                call_owned.actor.clone(),
                feature,
                &member,
            )?
            .prepared,
        )
    })??;
    finish(host, call, prepared, revision, out)
}

pub(super) fn connect_members(host: &dyn Host, call: &Request, args: ConnectArgs) -> ToolResult {
    let (document, revision, evaluated) = snapshot(host)?;
    stale(args.expected_revision, revision)?;
    let (d, e) = (&document, &evaluated);
    let part = |value: &str| -> Result<EntityId, ToolError> {
        let feature = member_id(d, value)?;
        Ok(model::read_member(d, feature)
            .map_err(ToolError::from)?
            .output
            .body)
    };
    let kind = match args.kind {
        ConnectionKindArg::Miter => ConnectionKind::Miter,
        ConnectionKindArg::Butt => ConnectionKind::Butt,
        ConnectionKindArg::Cope => ConnectionKind::Cope,
        ConnectionKindArg::Overlap => ConnectionKind::Overlap,
        ConnectionKindArg::Notch => ConnectionKind::Notch,
        ConnectionKindArg::TabSlot => ConnectionKind::TabSlot,
    };
    let edit = args.connection.as_deref().map(id).transpose()?;
    let previous = edit
        .map(|id| model::read_connection(d, id))
        .transpose()
        .map_err(ToolError::from)?;
    let connection = ConnectionDefinition {
        kind,
        members: [part(&args.members[0])?, part(&args.members[1])?],
        gap: opt(&args.gap, d, e)?,
        trim_to_stock: kind == ConnectionKind::Miter
            && previous
                .is_none_or(|value| value.trim_to_stock || value.kind != ConnectionKind::Miter),
    };
    let name = args.name.clone();
    let call_owned = call.clone();
    let (connection_id, prepared) = with(host, move |target| {
        revision_guard(target, revision)?;
        let session = target.session();
        let actor = call_owned.actor.clone();
        Ok::<_, ToolError>(match edit {
            Some(id) => (
                id,
                model::prepare_connection_edit(session, revision, actor, id, &connection)?,
            ),
            None => {
                let name =
                    name.ok_or_else(|| ToolError::invalid("A new connection needs a name"))?;
                model::prepare_connection(session, revision, actor, &name, &connection)?
            }
        })
    })??;
    finish(
        host,
        call,
        prepared,
        revision,
        json!({ "connection": connection_id }),
    )
}

fn end_json(e: &multicad_model::EndRecord) -> Value {
    json!({
        "treatment": e.kind.map_or("square", |k| k.label()),
        "connection": e.connection, "partner": e.partner,
        "angle_deg": e.angle_deg, "terminates": e.terminates,
        "long_point": e.long_point.map(|p| json!({ "face": p.face, "direction": p.direction })),
        "prep": prep_json(e.prep),
    })
}

pub(super) fn set_weld(host: &dyn Host, call: &Request, args: WeldArgs) -> ToolResult {
    use multicad_core::drawings::{WeldSide, WeldSymbol};
    let (document, revision, evaluated) = snapshot(host)?;
    stale(args.expected_revision, revision)?;
    let (d, e) = (&document, &evaluated);
    let weld = WeldDefinition {
        connection: id(&args.connection)?,
        mark: args.mark.clone(),
        symbol: match args.symbol {
            WeldSymbolArg::Fillet => WeldSymbol::Fillet,
            WeldSymbolArg::SquareGroove => WeldSymbol::SquareGroove,
            WeldSymbolArg::VGroove => WeldSymbol::VGroove,
            WeldSymbolArg::BevelGroove => WeldSymbol::BevelGroove,
            WeldSymbolArg::Plug => WeldSymbol::Plug,
            WeldSymbolArg::Spot => WeldSymbol::Spot,
            WeldSymbolArg::Seam => WeldSymbol::Seam,
        },
        side: match args.side {
            Some(WeldSideArg::Other) => WeldSide::Other,
            Some(WeldSideArg::Both) => WeldSide::Both,
            _ => WeldSide::Arrow,
        },
        size: opt(&args.size, d, e)?,
        length: opt(&args.length, d, e)?,
        all_around: args.all_around,
        field: args.field,
        process: args.process.clone().unwrap_or_default(),
        notes: args.notes.clone().unwrap_or_default(),
        frame_joint: None,
    };
    let edit = args.weld.as_deref().map(id).transpose()?;
    // A frame weld keeps the frame joint it documents (CAD-444).
    let mut weld = weld;
    if let Some(existing) = edit {
        weld.frame_joint = model::read_weld(d, existing)
            .ok()
            .and_then(|w| w.frame_joint);
    }
    let call_owned = call.clone();
    let (weld_id, prepared) = with(host, move |target| {
        revision_guard(target, revision)?;
        let session = target.session();
        let actor = call_owned.actor.clone();
        Ok::<_, ToolError>(match edit {
            Some(w) => (
                w,
                model::prepare_weld_edit(session, revision, actor, w, &weld)?,
            ),
            None => model::prepare_weld(session, revision, actor, &weld)?,
        })
    })??;
    // The schedule must resolve before the weld is committed.
    let model = compile(prepared.document(), revision, call)?;
    model.weld_schedule(prepared.document())?;
    let call = call.clone();
    let committed = with(host, move |target| commit(target, &call, prepared))??;
    Ok(json!({ "revision": committed, "weld": weld_id }))
}

pub(super) fn set_weld_sequence(host: &dyn Host, call: &Request, args: SequenceArgs) -> ToolResult {
    let sequence = SequenceDefinition {
        steps: args
            .steps
            .iter()
            .map(|s| {
                Ok(SequenceStep {
                    weld: id(&s.weld)?,
                    note: s.note.clone().unwrap_or_default(),
                })
            })
            .collect::<Result<_, ToolError>>()?,
    };
    let existing = args.sequence.as_deref().map(id).transpose()?;
    let name = args.name.clone().unwrap_or_else(|| "Weld sequence".into());
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, args.expected_revision)?;
        let (sequence_id, prepared) = model::prepare_sequence(
            target.session(),
            args.expected_revision,
            call.actor.clone(),
            existing,
            &name,
            &sequence,
        )?;
        let revision = commit(target, &call, prepared)?;
        Ok(json!({ "revision": revision, "sequence": sequence_id }))
    })?
}

fn weld_json(r: &multicad_model::WeldRecord, schedule_step: usize) -> Value {
    let status = match r.schedule_status {
        model::WeldScheduleStatus::Saved => "saved",
        model::WeldScheduleStatus::Suggested => "suggested",
        model::WeldScheduleStatus::Inserted => "inserted",
    };
    json!({
        "weld": r.weld, "mark": r.mark, "sequence": r.sequence, "step": r.step,
        "schedule_step": schedule_step, "schedule_status": status,
        "step_note": r.step_note, "connection": r.connection,
        "connection_name": r.connection_name, "joint": r.kind.label(),
        "members": r.members, "member_names": r.member_names,
        "position_mm": r.position, "joint_perimeter_mm": r.joint_perimeter_mm,
        "symbol": format!("{:?}", r.symbol), "side": format!("{:?}", r.side),
        "size_mm": r.size_mm, "length_mm": r.length_mm,
        "all_around": r.all_around, "field": r.field,
        "process": r.process, "notes": r.notes,
        "prep": prep_json(r.prep),
    })
}
/// A weld preparation in tool output (CAD-444).
fn prep_json(p: Option<model::ResolvedPrep>) -> Value {
    p.map_or(Value::Null, |p| {
        json!({ "groove": match p.groove {
            model::Groove::Bevel => "bevel",
            model::Groove::V => "v",
        }, "angle_deg": p.angle_deg, "land_mm": p.land_mm })
    })
}

pub(super) fn weld_schedule(host: &dyn Host, call: &Request, _: super::NoArgs) -> ToolResult {
    let (document, revision, _) = snapshot(host)?;
    let model = compile(&document, revision, call)?;
    let welds = model.weld_schedule(&document)?;
    let groups = multicad_model::group_cuts(&model.member_cut_list(&document)?);
    Ok(json!({
        "revision": revision,
        "scope": "Welds in the suggested or saved schedule with joint positions resolved from the current members, and identical member cuts grouped with quantities. Documentation only: not a welding procedure, distortion, strength, heat-input or structural-safety calculation. Joint perimeters are measured on plane cuts (round tubes by Ramanujan's ellipse approximation); copes report none.",
        "welds": welds.iter().enumerate().map(|(i, row)| weld_json(row, i + 1)).collect::<Vec<_>>(),
        "cut_groups": groups.iter().map(|g| json!({
            "quantity": g.quantity, "parts": g.parts, "names": g.names,
            "stock": g.stock, "designation": g.designation, "length_mm": g.length_mm,
            "start": { "treatment": g.ends[0].0, "angle_deg": g.ends[0].1, "long_point": g.long_faces[0] },
            "end": { "treatment": g.ends[1].0, "angle_deg": g.ends[1].1, "long_point": g.long_faces[1] },
            "long_points": g.long_points,
        })).collect::<Vec<_>>(),
    }))
}

pub(super) fn place_weld_plan(host: &dyn Host, call: &Request, args: WeldPlanArgs) -> ToolResult {
    use multicad_core::drawings::{self, AnnotationKind, PageAction};
    let (document, revision, _) = snapshot(host)?;
    stale(args.expected_revision, revision)?;
    let (book_id, page_id, view_id) = (id(&args.drawing)?, id(&args.page)?, id(&args.view)?);
    let book = drawings::read(&document, book_id).map_err(ToolError::from)?;
    let mut page = book
        .pages
        .iter()
        .find(|p| p.id == page_id)
        .cloned()
        .ok_or_else(|| ToolError::invalid("The page is not in this drawing"))?;
    let view = page
        .views
        .iter()
        .find(|v| v.id == view_id)
        .cloned()
        .ok_or_else(|| ToolError::invalid("The view is not on this page"))?;
    let model = compile(&document, revision, call)?;
    let records = model.weld_schedule(&document)?;
    if records.is_empty() {
        return Err(ToolError::invalid("There are no welds to place"));
    }
    if args.replace.unwrap_or(true) {
        let marks: Vec<&str> = records.iter().map(|r| r.mark.as_str()).collect();
        page.annotations.retain(|a| match &a.kind {
            AnnotationKind::Weld { tail, .. } => tail
                .split_whitespace()
                .next()
                .is_none_or(|m| !marks.contains(&m)),
            AnnotationKind::Table { title, .. } => title != "Weld sequence",
            _ => true,
        });
    }
    let placed = multicad_model::weld_plan_annotations(&records, &view, args.table_mm);
    let ids: Vec<EntityId> = placed.iter().map(|a| a.id).collect();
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
        Ok(json!({ "revision": revision, "annotations": ids }))
    })?
}

pub(super) fn weldment_cut_list(host: &dyn Host, call: &Request, _: super::NoArgs) -> ToolResult {
    let (document, revision, _) = snapshot(host)?;
    let model = compile(&document, revision, call)?;
    let records = model.member_cut_list(&document)?;
    let plates = model.plate_list(&document)?;
    Ok(json!({
        "revision": revision,
        "scope": "Lengths measured from the evaluated member solids along each member axis (overall length, farthest point to farthest point; span is the measured axial range from the path start). End angles: plane cuts from square (0 = square, 45 = right-angle miter); copes give the branch angle to the receiving axis. Rectangular sections use their stock's outside corner radius (inside radius = radius less wall); round sections are exact; angle root radii are not modeled. A geometric record, not a nesting plan, certified procedure or structural check.",
        "members": records.iter().map(|r| json!({
            "part": r.part, "feature": r.feature, "name": r.name,
            "material": r.material, "stock": r.stock, "stock_name": r.stock_name,
            "designation": r.designation, "shape": format!("{:?}", r.shape).to_lowercase(),
            "section_mm": r.section_mm, "wall_mm": r.wall_mm,
            "path": match &r.path {
                MemberPath::SketchLine { sketch, line } => json!({ "sketch": sketch, "line": line }),
                MemberPath::Points { .. } => json!({ "points": true }),
                MemberPath::FrameMember { frame, member } => json!({ "frame": frame, "member": member }),
            },
            "length_mm": r.length_mm, "nominal_length_mm": r.nominal_length_mm,
            "rotation_deg": r.rotation_deg,
            "anchor": r.anchor.map(|a| format!("{a:?}").to_lowercase()),
            "axis": r.frame.axis, "width_direction": r.frame.x, "height_direction": r.frame.y,
            "span_mm": r.span_mm,
            "start": end_json(&r.ends[0]), "end": end_json(&r.ends[1]),
            "volume_mm3": r.volume_mm3, "mass_kg": r.mass_kg, "fits_stock": r.fits_stock, "issues": r.issues,
            "slots": r.slots.iter().map(|(owner, h)| json!({
                "connection": owner, "size_mm": h.size_mm, "depth_mm": h.depth_mm,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        // Frame gussets and end caps (CAD-444): Parts of Project sheet stock.
        "plates": plates.iter().map(|p| json!({
            "part": p.part, "feature": p.feature, "name": p.name,
            "kind": p.kind.label(), "frame": p.frame, "node": p.node,
            "stock": p.stock, "stock_name": p.stock_name,
            "thickness_mm": p.thickness_mm, "volume_mm3": p.volume_mm3, "mass_kg": p.mass_kg,
        })).collect::<Vec<_>>(),
    }))
}

/// Build and solve a section from drawn elements or a canonical sketch.
fn section_sketch(
    shapes: Option<&[SectionShapeArg]>,
    canonical: Option<&Value>,
) -> Result<multicad_solver::profile_section::SolvedSection, ToolError> {
    use multicad_core::{
        constraint_sketch::Sketch,
        sketch_draw::{DrawInput, DrawRequest, PointInput},
    };
    use multicad_solver::profile_section::{draw_section, solve_profile_section};
    let sketch = match (shapes, canonical) {
        (Some(shapes), None) => {
            if shapes.is_empty() {
                return Err(ToolError::invalid("Give at least one section element"));
            }
            let mut sketch = Sketch::default();
            for shape in shapes {
                // Endpoints at existing coordinates reuse that point, so
                // separately given lines and arcs join into loops.
                let at = |sketch: &Sketch, p: [f64; 2]| {
                    sketch
                        .points
                        .iter()
                        .find(|q| q.position_mm == p)
                        .map_or(PointInput::Position(p), |q| PointInput::Existing(q.id))
                };
                let input = match shape.clone() {
                    SectionShapeArg::Rectangle {
                        corner_mm,
                        opposite_mm,
                    } => DrawInput::Rectangle {
                        a: at(&sketch, corner_mm),
                        b: at(&sketch, opposite_mm),
                    },
                    SectionShapeArg::Circle {
                        center_mm,
                        radius_mm,
                    } => DrawInput::Circle {
                        center: at(&sketch, center_mm),
                        radius_mm,
                    },
                    SectionShapeArg::Polygon { vertices_mm } => DrawInput::Polyline {
                        vertices: vertices_mm.iter().map(|p| at(&sketch, *p)).collect(),
                        closed: true,
                    },
                    SectionShapeArg::Line { start_mm, end_mm } => DrawInput::Line {
                        start: at(&sketch, start_mm),
                        end: at(&sketch, end_mm),
                    },
                    SectionShapeArg::Arc {
                        center_mm,
                        start_mm,
                        end_mm,
                        clockwise,
                    } => DrawInput::Arc {
                        center: at(&sketch, center_mm),
                        start: at(&sketch, start_mm),
                        end: at(&sketch, end_mm),
                        clockwise,
                    },
                };
                sketch = draw_section(
                    &sketch,
                    &DrawRequest {
                        input,
                        construction: false,
                    },
                )
                .map_err(ToolError::invalid)?;
            }
            sketch
        }
        (None, Some(value)) => serde_json::from_value::<Sketch>(value.clone()).map_err(|e| {
            ToolError::invalid(format!("section_sketch is not a constraint sketch: {e}"))
        })?,
        _ => {
            return Err(ToolError::invalid(
                "Give exactly one of section or section_sketch for sketch stock",
            ));
        }
    };
    solve_profile_section(&sketch).map_err(ToolError::invalid)
}

fn sketch_spec(
    designation: String,
    length_mm: f64,
    saw_kerf_mm: Option<f64>,
    solved: multicad_solver::profile_section::SolvedSection,
) -> StockKind {
    let [width_mm, height_mm] = solved.section.size_mm;
    StockKind::Profile {
        designation,
        length_mm,
        width_mm,
        height_mm,
        wall_mm: None,
        shape: ProfileShape::Sketch,
        section: Some(Box::new(materials::ProfileSketch {
            sketch: solved.sketch,
        })),
        corner_radius_mm: None,
        web_mm: None,
        standard_size: None,
        saw_kerf_mm,
    }
}

/// Replace the owned section of sketch-based profile stock. Members using
/// the stock are rebuilt natively before the one transaction commits.
pub(super) fn edit_profile_stock_section(
    host: &dyn Host,
    call: &Request,
    args: EditProfileSectionArgs,
) -> ToolResult {
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, args.expected_revision)?;
        let session = target.session();
        let stock_id = id(&args.stock)?;
        let entity = session
            .document()
            .get(stock_id)
            .ok_or_else(|| ToolError::invalid(format!("{} is not in the document", args.stock)))?;
        let Some(LibraryDefinition::Stock(stock)) = materials::read(entity)? else {
            return Err(ToolError::invalid(format!("{} is not stock", args.stock)));
        };
        let StockKind::Profile {
            designation,
            length_mm,
            shape: ProfileShape::Sketch,
            saw_kerf_mm,
            ..
        } = &stock.specification
        else {
            return Err(ToolError::invalid(
                "Only sketch-based profile stock has an editable section",
            ));
        };
        let solved = section_sketch(args.section.as_deref(), args.section_sketch.as_ref())?;
        let edited = LibraryDefinition::Stock(Stock {
            material: stock.material,
            // The section edit keeps the stock's saw kerf.
            paneling: None,
            specification: sketch_spec(designation.clone(), *length_mm, *saw_kerf_mm, solved),
        });
        let mut replacement = entity.clone();
        let EntityData::Extension { definition, .. } = &mut replacement.data else {
            unreachable!("stock is an extension")
        };
        definition.data =
            serde_json::to_value(&edited).map_err(|e| ToolError::invalid(e.to_string()))?;
        edited
            .validate()
            .map_err(|e| ToolError::invalid(e.to_string()))?;
        let prepared = materials::prepare_library(
            session,
            args.expected_revision,
            call.actor.clone(),
            &[replacement],
        )?;
        compile(prepared.document(), args.expected_revision + 1, &call)?;
        let revision = commit(target, &call, prepared)?;
        Ok(json!({ "revision": revision, "stock": stock_id }))
    })?
}

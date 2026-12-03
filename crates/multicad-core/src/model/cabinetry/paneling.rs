//! Rectangular paneling uses installed coverage for the model and preserves the
//! factory-cut dimensions of each blank as separate manufacturing provenance.
use super::{
    GrainAxis, PanelDefinition, PanelEdgeName, PanelEdges, PanelPlane, PanelSource, definition,
    invalid, parse, prepare::panel_entities, read_panel, read_panel_stock,
};
use crate::{
    commands::{Actor, CommandError, Request, Session},
    document::{Document, DocumentError, Entity, EntityData, EntityId, Mutation},
    materials::{Grain, PanelEdgeProfile, PanelStockLayout, StockKind},
    model::{
        BodyOutput, CreatedBody, ModelPrepared,
        common::{error, revision},
        length,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

mod manual;
#[cfg(test)]
mod tests;
pub use manual::*;
mod attached;
mod authoring;
pub use attached::*;
pub use authoring::{
    PanelingEditId, SavedPaneling, is_paneling_group, is_paneling_piece, paneling_layout_for,
    requires_editable_paneling,
};

pub const PANELING_KIND: &str = "cabinetry.paneling";
pub const PANELING_CAPABILITY: &str = "cabinetry.paneling.1";
pub const EDITABLE_PANELING_CAPABILITY: &str = "cabinetry.paneling.editable.1";
pub const MAX_PANELING_PIECES: usize = 512;
const MIN_SIZE_MM: f64 = 1e-5;
const MODEL_LIMIT_MM: f64 = 1e7;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelingInput {
    pub stock: EntityId,
    pub plane: PanelPlane,
    pub origin_mm: [f64; 3],
    /// Target coverage along the stock length (local U).
    pub width_mm: f64,
    /// Target coverage across courses (local V).
    pub height_mm: f64,
    /// Center the seam of alternate two-piece courses. Larger walls start
    /// alternate courses with half of a full installed stock length.
    pub stagger: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelingPiece {
    pub course: usize,
    pub position: usize,
    pub u_mm: f64,
    pub v_mm: f64,
    pub cover_length_mm: f64,
    pub cover_width_mm: f64,
    pub cut_length_mm: f64,
    pub cut_width_mm: f64,
    /// U start, U end, V start, V end. `None` marks a cut square edge.
    pub factory_edges: [Option<PanelEdgeProfile>; 4],
}

impl PanelingPiece {
    fn name(self) -> String {
        format!("Course {} · panel {}", self.course, self.position)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PanelingPlan {
    pub input: PanelingInput,
    pub thickness_mm: f64,
    pub grain: GrainAxis,
    pub pieces: Vec<PanelingPiece>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelingSeamSide {
    /// One-based course and panel within that course.
    pub course: usize,
    pub position: usize,
    pub edge: PanelEdgeName,
    /// `None` marks a cut square edge, distinct from a factory square edge.
    pub profile: Option<PanelEdgeProfile>,
}

impl PanelingSeamSide {
    fn new(piece: PanelingPiece, edge: PanelEdgeName) -> Self {
        let index = match edge {
            PanelEdgeName::UStart => 0,
            PanelEdgeName::UEnd => 1,
            PanelEdgeName::VStart => 2,
            PanelEdgeName::VEnd => 3,
        };
        Self {
            course: piece.course,
            position: piece.position,
            edge,
            profile: piece.factory_edges[index],
        }
    }
}

impl fmt::Display for PanelingSeamSide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let edge = match self.edge {
            PanelEdgeName::UStart => "left edge",
            PanelEdgeName::UEnd => "right edge",
            PanelEdgeName::VStart => "bottom edge",
            PanelEdgeName::VEnd => "top edge",
        };
        let profile = match self.profile {
            Some(PanelEdgeProfile::Square) => "factory square",
            Some(PanelEdgeProfile::Tongue) => "tongue",
            Some(PanelEdgeProfile::Groove) => "groove",
            None => "cut square",
        };
        write!(
            f,
            "Course {} · panel {} {edge} ({profile})",
            self.course, self.position
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelingError {
    Document(DocumentError),
    IncompatibleSeam {
        first: PanelingSeamSide,
        second: PanelingSeamSide,
    },
}

impl From<DocumentError> for PanelingError {
    fn from(error: DocumentError) -> Self {
        Self::Document(error)
    }
}

impl fmt::Display for PanelingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Document(error) => fmt::Display::fmt(error, f),
            Self::IncompatibleSeam { first, second } => {
                write!(f, "{first} cannot mate with {second}")
            }
        }
    }
}

impl std::error::Error for PanelingError {}

#[derive(Clone, Copy)]
struct Span {
    start: f64,
    length: f64,
    cut_start: bool,
    cut_end: bool,
}

fn bounded_size(value: f64) -> bool {
    (MIN_SIZE_MM..=MODEL_LIMIT_MM).contains(&value)
}

fn bounded_origin(origin: [f64; 3]) -> bool {
    origin
        .iter()
        .all(|coordinate| coordinate.abs() <= MODEL_LIMIT_MM)
}

fn roundoff(extent: f64, cover: f64) -> f64 {
    16. * f64::EPSILON * extent.max(cover)
}

fn spans(extent: f64, cover: f64, stagger: bool) -> Result<Vec<Span>, DocumentError> {
    let tolerance = roundoff(extent, cover);
    let half = extent / 2.;
    if stagger && bounded_size(half) && half <= cover + tolerance {
        let trimmed = half < cover - tolerance;
        return Ok(vec![
            Span {
                start: 0.,
                length: half,
                cut_start: trimmed,
                cut_end: false,
            },
            Span {
                start: half,
                length: extent - half,
                cut_start: false,
                cut_end: trimmed,
            },
        ]);
    }
    let stagger = stagger && bounded_size(cover / 2.) && extent > cover / 2. + tolerance;
    let mut result = Vec::new();
    let mut start = 0.;
    while start < extent {
        if result.len() >= MAX_PANELING_PIECES {
            return Err(invalid("Paneling exceeds the 512-piece layout limit"));
        }
        let cut_start = stagger && result.is_empty();
        let available = if cut_start { cover / 2. } else { cover };
        let remaining = extent - start;
        let end = if remaining <= available + tolerance {
            extent
        } else {
            start + available
        };
        let length = end - start;
        if !bounded_size(length) {
            return Err(invalid(
                "Paneling leaves a piece below the minimum feature size",
            ));
        }
        result.push(Span {
            start,
            length,
            cut_start,
            cut_end: remaining < available - tolerance,
        });
        start = end;
    }
    Ok(result)
}

fn seam(
    first: PanelingPiece,
    second: PanelingPiece,
    edges: [PanelEdgeName; 2],
) -> Result<(), PanelingError> {
    use PanelEdgeProfile::{Groove, Square, Tongue};
    let first = PanelingSeamSide::new(first, edges[0]);
    let second = PanelingSeamSide::new(second, edges[1]);
    if matches!(
        (first.profile, second.profile),
        (Some(Square), Some(Square)) | (Some(Tongue), Some(Groove)) | (Some(Groove), Some(Tongue))
    ) {
        return Ok(());
    }
    Err(PanelingError::IncompatibleSeam { first, second })
}

fn blank_size(
    piece: PanelingPiece,
    layout: &PanelStockLayout,
    physical: f64,
    full_cover: f64,
    axis: usize,
) -> Result<f64, DocumentError> {
    use PanelEdgeProfile::Tongue;
    let edges = 2 * axis..2 * axis + 2;
    let tongue_count = layout.edges[edges.clone()]
        .iter()
        .filter(|&&edge| edge == Tongue)
        .count();
    let retained = piece.factory_edges[edges]
        .iter()
        .filter(|&&edge| edge == Some(Tongue))
        .count();
    // Only the difference between physical and cover size is authored. A
    // single tongue can account for that whole protrusion; two tongues whose
    // protrusions must be separated would need per-edge measurements.
    let allowance = physical - full_cover;
    let cover = if axis == 0 {
        piece.cover_length_mm
    } else {
        piece.cover_width_mm
    };
    if allowance == 0. || retained == 0 {
        Ok(cover)
    } else if retained == tongue_count {
        Ok(cover + allowance)
    } else {
        let axis = if axis == 0 { "U" } else { "V" };
        Err(invalid(format!(
            "{} trims one of two {axis} tongues. The stock cover does not specify their individual protrusions",
            piece.name(),
        )))
    }
}

/// Plan a rectangular coverage and check every seam before preparing any edit.
pub fn plan_paneling(
    document: &Document,
    input: &PanelingInput,
) -> Result<PanelingPlan, DocumentError> {
    plan_paneling_detailed(document, input).map_err(|error| match error {
        PanelingError::Document(error) => error,
        error @ PanelingError::IncompatibleSeam { .. } => invalid(error.to_string()),
    })
}

/// Plan the same layout with structured details for incompatible seams.
pub fn plan_paneling_detailed(
    document: &Document,
    input: &PanelingInput,
) -> Result<PanelingPlan, PanelingError> {
    use PanelEdgeName::{UEnd, UStart, VEnd, VStart};
    let PanelingStock {
        physical: [length_mm, width_mm],
        thickness_mm,
        grain,
        layout,
    } = paneling_stock(document, input)?;
    let courses = spans(input.height_mm, layout.cover_width_mm, false)?;
    let full = spans(input.width_mm, layout.cover_length_mm, false)?;
    let alternate = (input.stagger && courses.len() > 1)
        .then(|| spans(input.width_mm, layout.cover_length_mm, true))
        .transpose()?;
    let normal_courses = courses.len().div_ceil(2);
    let alternate_courses = courses.len() / 2;
    let piece_count =
        normal_courses * full.len() + alternate_courses * alternate.as_ref().unwrap_or(&full).len();
    if piece_count > MAX_PANELING_PIECES {
        return Err(invalid("Paneling exceeds the 512-piece layout limit").into());
    }
    let mut pieces: Vec<PanelingPiece> = Vec::with_capacity(piece_count);
    let mut previous_course = None;
    for (course, v) in courses.into_iter().enumerate() {
        let start = pieces.len();
        let lengths = if course % 2 == 0 {
            &full
        } else {
            alternate.as_ref().unwrap_or(&full)
        };
        for (position, u) in lengths.iter().enumerate() {
            let cut_edges = [u.cut_start, u.cut_end, v.cut_start, v.cut_end];
            let factory_edges =
                std::array::from_fn(|edge| (!cut_edges[edge]).then_some(layout.edges[edge]));
            let piece = PanelingPiece {
                course: course + 1,
                position: position + 1,
                u_mm: u.start,
                v_mm: v.start,
                cover_length_mm: u.length,
                cover_width_mm: v.length,
                cut_length_mm: u.length,
                cut_width_mm: v.length,
                factory_edges,
            };
            if position > 0 {
                seam(pieces[pieces.len() - 1], piece, [UEnd, UStart])?;
            } else if let Some(previous) = previous_course {
                // Every piece in a course retains the same V-edge profiles.
                seam(pieces[previous], piece, [VEnd, VStart])?;
            }
            pieces.push(piece);
        }
        previous_course = Some(start);
    }
    for piece in &mut pieces {
        piece.cut_length_mm = blank_size(*piece, &layout, length_mm, layout.cover_length_mm, 0)?;
        piece.cut_width_mm = blank_size(*piece, &layout, width_mm, layout.cover_width_mm, 1)?;
    }
    Ok(PanelingPlan {
        input: input.clone(),
        thickness_mm,
        grain,
        pieces,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelingStock {
    physical: [f64; 2],
    thickness_mm: f64,
    grain: GrainAxis,
    layout: PanelStockLayout,
}

fn paneling_stock(
    document: &Document,
    input: &PanelingInput,
) -> Result<PanelingStock, DocumentError> {
    if !bounded_size(input.width_mm)
        || !bounded_size(input.height_mm)
        || !bounded_origin(input.origin_mm)
    {
        return Err(invalid(
            "Enter positive paneling dimensions and an origin within model bounds",
        ));
    }
    let stock = read_panel_stock(document, input.stock)?;
    let StockKind::Panel {
        length_mm,
        width_mm,
        thickness_mm,
        grain,
    } = stock.specification
    else {
        unreachable!("read_panel_stock checks stock kind");
    };
    let layout = stock.paneling.unwrap_or(PanelStockLayout {
        edges: [PanelEdgeProfile::Square; 4],
        cover_length_mm: length_mm,
        cover_width_mm: width_mm,
    });
    let stock = PanelingStock {
        physical: [length_mm, width_mm],
        thickness_mm,
        // Even stock without declared grain retains a fixed U/V orientation
        // because factory profiles belong to specific sides of its blank.
        grain: if grain == Grain::AcrossLength {
            GrainAxis::V
        } else {
            GrainAxis::U
        },
        layout,
    };
    validate_paneling_stock(input, &stock)?;
    Ok(stock)
}

fn validate_paneling_stock(
    input: &PanelingInput,
    stock: &PanelingStock,
) -> Result<(), DocumentError> {
    let [length_mm, width_mm] = stock.physical;
    let thickness_mm = stock.thickness_mm;
    let layout = &stock.layout;
    layout.validate_for_stock_dimensions(length_mm, width_mm)?;
    if !bounded_size(length_mm)
        || !bounded_size(width_mm)
        || !bounded_size(thickness_mm)
        || !bounded_size(layout.cover_length_mm)
        || !bounded_size(layout.cover_width_mm)
    {
        return Err(invalid(
            "Paneling stock dimensions and cover must be within model bounds",
        ));
    }
    let (u, v) = input.plane.axes();
    let n = super::cross(u, v);
    if !bounded_origin(std::array::from_fn(|axis| {
        input.origin_mm[axis]
            + u[axis] * input.width_mm
            + v[axis] * input.height_mm
            + n[axis] * thickness_mm
    })) {
        return Err(invalid("Paneling extends outside model bounds"));
    }

    Ok(())
}

#[derive(Clone, Debug)]
pub struct PanelingRequest {
    pub name: String,
    pub component: EntityId,
    pub plan: PanelingPlan,
    provenance: EntityId,
    outputs: Vec<CreatedBody>,
    editable: Option<EditablePaneling>,
    editing: bool,
}

impl PanelingRequest {
    pub fn new(name: impl Into<String>, plan: PanelingPlan) -> Self {
        Self {
            name: name.into(),
            component: EntityId::new(),
            provenance: EntityId::new(),
            outputs: plan
                .pieces
                .iter()
                .map(|_| CreatedBody {
                    body: EntityId::new(),
                    feature: EntityId::new(),
                })
                .collect(),
            plan,
            editable: None,
            editing: false,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelingRecord {
    component: EntityId,
    stock: EntityId,
    grain: GrainAxis,
    pieces: Vec<RecordedPiece>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layout: Option<EditablePaneling>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stock_at_apply: Option<PanelingStock>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordedPiece {
    body: EntityId,
    feature: EntityId,
    piece: PanelingPiece,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grain: Option<GrainAxis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generated_name: Option<String>,
}

/// Create one Component, ordinary visible panel Parts and their manufacturing
/// provenance as one edit. The preview plan must still match current stock.
pub fn prepare_paneling(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    request: &PanelingRequest,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    if request.name.trim().is_empty() || request.name.len() > 1000 {
        return Err(error("Paneling component name must contain 1–1000 bytes"));
    }
    if let Some(layout) = &request.editable {
        return authoring::prepare_editable(session, expected_revision, actor, request, layout);
    }
    let document = session.document();
    let plan = plan_paneling(document, &request.plan.input)?;
    if plan != request.plan || plan.pieces.len() != request.outputs.len() {
        return Err(error("Paneling stock changed. Rebuild the layout preview"));
    }
    let mut ids = BTreeSet::new();
    if [request.component, request.provenance]
        .into_iter()
        .chain(
            request
                .outputs
                .iter()
                .flat_map(|part| [part.body, part.feature]),
        )
        .any(|id| id.is_nil() || document.get(id).is_some() || !ids.insert(id))
    {
        return Err(error(
            "Paneling needs new and distinct component, layout and panel identities",
        ));
    }

    let mut component = Entity::new(&request.name, EntityData::Assembly { instances: vec![] });
    component.id = request.component;
    let mut edits = vec![Mutation::Insert(component)];
    let (u, v) = plan.input.plane.axes();
    let mut records = Vec::with_capacity(plan.pieces.len());
    for (&piece, output) in plan.pieces.iter().zip(&request.outputs) {
        let origin = std::array::from_fn(|axis| {
            length(plan.input.origin_mm[axis] + u[axis] * piece.u_mm + v[axis] * piece.v_mm)
        });
        let panel = PanelDefinition {
            output: BodyOutput { body: output.body },
            source: PanelSource::Rectangle {
                stock: plan.input.stock,
                plane: plan.input.plane,
                origin,
                length: length(piece.cover_length_mm),
                width: length(piece.cover_width_mm),
            },
            grain: plan.grain,
            edges: PanelEdges::default(),
            oversize: None,
        };
        let name = &request.name[..request.name.floor_char_boundary(960)];
        let name = format!(
            "{name} · course {} · panel {}",
            piece.course, piece.position
        );
        edits.extend(panel_entities(
            document,
            output,
            &name,
            &panel,
            plan.input.stock,
        )?);
        records.push(RecordedPiece {
            body: output.body,
            feature: output.feature,
            piece,
            grain: None,
            generated_name: None,
        });
    }
    let record = PanelingRecord {
        component: request.component,
        stock: plan.input.stock,
        grain: plan.grain,
        pieces: records,
        layout: None,
        stock_at_apply: None,
    };
    let mut provenance = Entity::new(
        "Paneling layout provenance",
        EntityData::Extension {
            definition: definition(PANELING_KIND, &record)?,
            // Historical manufacturing metadata does not own independent panel Parts.
            inputs: vec![],
        },
    );
    provenance.id = request.provenance;
    edits.push(Mutation::Insert(provenance));
    let mut hierarchy = document.hierarchy().clone();
    hierarchy
        .members
        .entry(hierarchy.active_component.unwrap_or(document.id()))
        .or_default()
        .push(request.component);
    hierarchy.members.insert(
        request.component,
        request
            .outputs
            .iter()
            .flat_map(|part| [part.body, part.feature])
            .collect(),
    );
    edits.push(Mutation::SetHierarchy(hierarchy));
    Ok(ModelPrepared {
        prepared: session.prepare(Request {
            expected_revision,
            actor,
            label: "Create paneling layout".into(),
            edits,
        })?,
        outputs: request.outputs.clone(),
    })
}

fn records(
    document: &Document,
) -> Result<BTreeMap<EntityId, (EntityId, GrainAxis, RecordedPiece)>, DocumentError> {
    let mut pieces = BTreeMap::new();
    for entity in document.entities() {
        let EntityData::Extension { definition, inputs } = &entity.data else {
            continue;
        };
        if definition.type_id != PANELING_KIND {
            continue;
        }
        let record: PanelingRecord = parse(definition, PANELING_KIND)?;
        if !inputs.is_empty()
            || record.component.is_nil()
            || record.stock.is_nil()
            || record.pieces.is_empty()
            || record.pieces.len() > MAX_PANELING_PIECES
        {
            return Err(invalid("Invalid paneling layout provenance"));
        }
        authoring::verify_receipts(&record)?;
        let mut positions = BTreeSet::new();
        for entry in record.pieces {
            let p = entry.piece;
            if entry.body.is_nil()
                || entry.feature.is_nil()
                || entry.feature == entry.body
                || p.course == 0
                || p.position == 0
                || !positions.insert((p.course, p.position))
                || !(0. ..=MODEL_LIMIT_MM).contains(&p.u_mm)
                || !(0. ..=MODEL_LIMIT_MM).contains(&p.v_mm)
                || ![
                    p.cover_length_mm,
                    p.cover_width_mm,
                    p.cut_length_mm,
                    p.cut_width_mm,
                ]
                .into_iter()
                .all(bounded_size)
                || p.cut_length_mm < p.cover_length_mm
                || p.cut_width_mm < p.cover_width_mm
            {
                return Err(invalid("Invalid paneling piece provenance"));
            }
            if pieces
                .insert(
                    entry.body,
                    (record.stock, entry.grain.unwrap_or(record.grain), entry),
                )
                .is_some()
            {
                return Err(invalid("Two paneling layouts claim the same panel Part"));
            }
        }
    }
    Ok(pieces)
}

pub(super) fn validate_paneling(document: &Document) -> Result<(), DocumentError> {
    records(document)?;
    attached::validate(document)
}

/// Manufacturing metadata for the matching original rectangular Parts.
/// Independent edits that change size, stock, grain or allowance fall back to
/// the ordinary cut record. A move or rename does not change the cut blank.
pub fn paneling_pieces(
    document: &Document,
) -> Result<BTreeMap<EntityId, PanelingPiece>, DocumentError> {
    let mut pieces = BTreeMap::new();
    for (body, (stock, grain, entry)) in records(document)? {
        if super::panel_feature(document, body) != Some(entry.feature) {
            continue;
        }
        let panel = read_panel(document, entry.feature)?;
        if let PanelSource::Rectangle {
            stock: current_stock,
            length: current_length,
            width: current_width,
            ..
        } = panel.source
            && current_stock == stock
            && current_length == length(entry.piece.cover_length_mm)
            && current_width == length(entry.piece.cover_width_mm)
            && panel.grain == grain
            && panel.edges.is_empty()
            && panel.oversize.is_none()
        {
            pieces.insert(body, entry.piece);
        }
    }
    Ok(pieces)
}

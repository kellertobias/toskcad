//! A stock layout attached to an existing panel. Tiles are manufacturing
//! metadata and the source Part remains the only modeled panel.
use super::*;
use crate::{
    document::Link,
    parameters::{self, EvaluatedParameters},
};

pub const PANELING_ATTACHMENT_KIND: &str = "cabinetry.paneling_attachment";
pub const PANELING_ATTACHMENT_CAPABILITY: &str = "cabinetry.paneling_attachment.1";

#[derive(Clone, Debug, PartialEq)]
pub struct SavedPanelingAttachment {
    pub id: EntityId,
    /// The current source outline and the original tile placements.
    pub layout: EditablePaneling,
    /// Saved manufacturing receipts, available while the outline and stock agree.
    pub pieces: Option<Vec<PanelingPiece>>,
}

#[derive(Clone, Debug)]
pub enum PanelingAttachmentRequest {
    Save {
        source: EntityId,
        id: EntityId,
        layout: EditablePaneling,
    },
    Remove {
        source: EntityId,
        id: EntityId,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attachment {
    source: EntityId,
    layout: EditablePaneling,
    stock_at_apply: PanelingStock,
    pieces: Vec<PanelingPiece>,
}

fn source_panel(document: &Document, part: EntityId) -> Option<PanelDefinition> {
    let feature = super::super::panel_feature(document, part)?;
    if !matches!(
        document.get(feature).map(|entity| &entity.data),
        Some(EntityData::Feature {
            suppressed: false,
            ..
        })
    ) || is_paneling_piece(document, part)
    {
        return None;
    }
    let panel = read_panel(document, feature).ok()?;
    (panel.output.body == part && matches!(panel.source, PanelSource::Rectangle { .. }))
        .then_some(panel)
}

/// A selected ordinary rectangle Part can own an optional stock layout.
pub fn paneling_source(document: &Document, selection: EntityId) -> Option<EntityId> {
    source_panel(document, selection).map(|_| selection)
}

/// Whether a stored attachment points to this Part, without checking its layout or stock.
pub fn has_attached_paneling(document: &Document, source_part: EntityId) -> bool {
    document.entities().any(|entity| {
        matches!(&entity.data, EntityData::Extension { definition, inputs }
            if definition.type_id == PANELING_ATTACHMENT_KIND
                && matches!(inputs.as_slice(), [link] if link.target == source_part && link.role == "panel"))
    })
}

/// Resolve the panel outline in its local length and width axes. Placement in
/// the model does not affect a stock layout.
pub fn paneling_source_input(
    document: &Document,
    source_part: EntityId,
) -> Result<PanelingInput, DocumentError> {
    let panel = source_panel(document, source_part)
        .ok_or_else(|| invalid("Choose an ordinary rectangular panel for paneling"))?;
    let parameters = parameters::evaluate(document).map_err(|error| invalid(error.to_string()))?;
    source_input(document, &parameters, &panel)
}

fn source_input(
    document: &Document,
    parameters: &EvaluatedParameters,
    panel: &PanelDefinition,
) -> Result<PanelingInput, DocumentError> {
    let resolved = super::super::resolve_panel(document, parameters, panel)?;
    let super::super::PanelShape::Box(shape) = resolved.shape else {
        return Err(invalid("Paneling needs a rectangular panel outline"));
    };
    Ok(PanelingInput {
        stock: resolved.stock,
        plane: PanelPlane::Xy,
        origin_mm: [0.; 3],
        width_mm: shape.length_mm,
        height_mm: shape.width_mm,
        stagger: false,
    })
}

fn complete_pieces(
    layout: &EditablePaneling,
    stock: &PanelingStock,
) -> Result<Vec<PanelingPiece>, DocumentError> {
    let draft = manual::draft_against(layout, stock)?;
    if !draft.issues.is_empty() || draft.plan.pieces.is_empty() {
        return Err(invalid(
            "Resolve gaps, overlaps and incompatible seams before saving the paneling layout",
        ));
    }
    Ok(draft.plan.pieces)
}

fn records(
    document: &Document,
) -> Result<BTreeMap<EntityId, (EntityId, Attachment)>, DocumentError> {
    let mut records = BTreeMap::new();
    for entity in document.entities() {
        let EntityData::Extension { definition, inputs } = &entity.data else {
            continue;
        };
        if definition.type_id != PANELING_ATTACHMENT_KIND {
            continue;
        }
        let record: Attachment = parse(definition, PANELING_ATTACHMENT_KIND)?;
        let input = &record.layout.input;
        if record.source.is_nil()
            || record.source == document.id()
            || inputs.as_slice() != [Link::new(record.source, "panel")]
            || document
                .get(record.source)
                .is_some_and(|source| !matches!(source.data, EntityData::Part { .. }))
            || input.stock.is_nil()
            || input.plane != PanelPlane::Xy
            || input.origin_mm != [0.; 3]
        {
            return Err(invalid("Invalid attached paneling source or link"));
        }
        if complete_pieces(&record.layout, &record.stock_at_apply)? != record.pieces {
            return Err(invalid(
                "Saved paneling tiles and factory cut receipts disagree",
            ));
        }
        if records.insert(record.source, (entity.id, record)).is_some() {
            return Err(invalid("A panel can have only one paneling attachment"));
        }
    }
    Ok(records)
}

pub(super) fn validate(document: &Document) -> Result<(), DocumentError> {
    records(document).map(|_| ())
}

fn reopen(
    document: &Document,
    parameters: &EvaluatedParameters,
    id: EntityId,
    record: Attachment,
) -> Result<Option<SavedPanelingAttachment>, DocumentError> {
    let Some(panel) = source_panel(document, record.source) else {
        return Ok(None);
    };
    let mut layout = record.layout;
    let mut current = source_input(document, parameters, &panel)?;
    current.stagger = layout.input.stagger;
    let receipts_match = layout.input == current
        && paneling_stock(document, &current).is_ok_and(|stock| stock == record.stock_at_apply);
    layout.input = current;
    Ok(Some(SavedPanelingAttachment {
        id,
        layout,
        pieces: receipts_match.then_some(record.pieces),
    }))
}

pub fn attached_paneling_for(
    document: &Document,
    source_part: EntityId,
) -> Result<Option<SavedPanelingAttachment>, DocumentError> {
    let Some((id, record)) = records(document)?.remove(&source_part) else {
        return Ok(None);
    };
    let parameters = parameters::evaluate(document).map_err(|error| invalid(error.to_string()))?;
    reopen(document, &parameters, id, record)
}

/// Read all attached layouts for one manufacturing report.
pub fn paneling_attachments(
    document: &Document,
) -> Result<BTreeMap<EntityId, SavedPanelingAttachment>, DocumentError> {
    let records = records(document)?;
    let mut saved = BTreeMap::new();
    if records.is_empty() {
        return Ok(saved);
    }
    let parameters = parameters::evaluate(document).map_err(|error| invalid(error.to_string()))?;
    for (source, (id, record)) in records {
        if let Some(layout) = reopen(document, &parameters, id, record)? {
            saved.insert(source, layout);
        }
    }
    Ok(saved)
}

/// Save or remove only the manufacturing layout for a panel, leaving every
/// model Part and feature intact.
pub fn prepare_paneling_attachment(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    request: &PanelingAttachmentRequest,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    let records = records(document)?;
    let (label, edit) = match request {
        PanelingAttachmentRequest::Save { source, id, layout } => {
            let existing = records.get(source).map(|(id, _)| *id);
            if existing.is_some_and(|existing| existing != *id)
                || (existing.is_none()
                    && (id.is_nil() || *id == document.id() || document.get(*id).is_some()))
            {
                return Err(error("The paneling attachment identity has changed"));
            }
            let panel = source_panel(document, *source)
                .ok_or_else(|| invalid("Choose an ordinary rectangular panel for paneling"))?;
            let mut input = source_input(document, session.parameters(), &panel)?;
            input.stagger = layout.input.stagger;
            if layout.input != input {
                return Err(error(
                    "The source panel outline or stock changed. Reopen the layout",
                ));
            }
            let stock_at_apply = paneling_stock(document, &input)?;
            let pieces = complete_pieces(layout, &stock_at_apply)?;
            let record = Attachment {
                source: *source,
                layout: layout.clone(),
                stock_at_apply,
                pieces,
            };
            let mut entity = Entity::new(
                "Paneling layout",
                EntityData::Extension {
                    definition: definition(PANELING_ATTACHMENT_KIND, &record)?,
                    inputs: vec![Link::new(*source, "panel")],
                },
            );
            entity.id = *id;
            if existing.is_some() {
                ("Edit paneling layout", Mutation::Replace(entity))
            } else {
                ("Define paneling", Mutation::Insert(entity))
            }
        }
        PanelingAttachmentRequest::Remove { source, id } => {
            if !records.get(source).is_some_and(|(saved, _)| saved == id) {
                return Err(error("Choose this panel's saved paneling layout"));
            }
            ("Remove paneling layout", Mutation::Remove(*id))
        }
    };
    Ok(ModelPrepared {
        prepared: session.prepare(Request {
            expected_revision,
            actor,
            label: label.into(),
            edits: vec![edit],
        })?,
        outputs: vec![],
    })
}

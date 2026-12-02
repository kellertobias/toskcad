//! Edit a paneling record and its real Parts in one transaction.
use super::super::prepare::{remove_panel, restock};
use super::{manual::tile_from_piece, *};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelingEditId {
    pub component: EntityId,
    pub provenance: EntityId,
}

pub struct SavedPaneling {
    pub id: PanelingEditId,
    pub name: String,
    pub layout: EditablePaneling,
}

pub fn requires_editable_paneling(document: &Document) -> bool {
    document.entities().any(|entity| {
        matches!(&entity.data, EntityData::Extension { definition, .. }
            if definition.type_id == PANELING_KIND && definition.data.get("layout").is_some_and(|layout| !layout.is_null()))
    })
}

pub fn is_paneling_group(document: &Document, group: EntityId) -> bool {
    let group = group.to_string();
    document.entities().any(|entity| {
        matches!(&entity.data, EntityData::Extension { definition, .. }
            if definition.type_id == PANELING_KIND
                && definition.data.get("component").and_then(serde_json::Value::as_str) == Some(group.as_str()))
    })
}

/// A Part whose placement is authored by a saved paneling layout.
pub fn is_paneling_piece(document: &Document, part: EntityId) -> bool {
    let part = part.to_string();
    document.entities().any(|entity| {
        matches!(&entity.data, EntityData::Extension { definition, .. }
            if definition.type_id == PANELING_KIND
                && definition.data.get("pieces").and_then(serde_json::Value::as_array).is_some_and(|pieces| {
                    pieces.iter().any(|piece| piece.get("body").and_then(serde_json::Value::as_str) == Some(part.as_str()))
                }))
    })
}

pub(super) fn verify_receipts(record: &PanelingRecord) -> Result<(), DocumentError> {
    let (layout, stock) = match (&record.layout, &record.stock_at_apply) {
        (None, None) => return Ok(()),
        (Some(layout), Some(stock)) => (layout, stock),
        _ => {
            return Err(invalid(
                "Editable paneling needs a layout and the factory stock measurements used to cut it",
            ));
        }
    };
    let draft = manual::draft_against(layout, stock)?;
    if !draft.issues.is_empty()
        || layout.input.stock != record.stock
        || layout.tiles.len() != record.pieces.len()
        || stock.grain != record.grain
        || layout
            .tiles
            .iter()
            .zip(&record.pieces)
            .zip(&draft.plan.pieces)
            .any(|((tile, entry), expected)| {
                tile.body != entry.body
                    || tile.feature != entry.feature
                    || entry.grain != Some(tile.turn.grain(record.grain))
                    || entry.piece != *expected
            })
    {
        return Err(invalid("Editable tile placements and cut records disagree"));
    }
    Ok(())
}

pub fn paneling_layout_for(
    document: &Document,
    selection: EntityId,
) -> Result<Option<SavedPaneling>, DocumentError> {
    for entity in document.entities() {
        let EntityData::Extension { definition, .. } = &entity.data else {
            continue;
        };
        if definition.type_id != PANELING_KIND {
            continue;
        }
        let record: PanelingRecord = parse(definition, PANELING_KIND)?;
        if record.component != selection
            && entity.id != selection
            && !record
                .pieces
                .iter()
                .any(|piece| piece.body == selection || piece.feature == selection)
        {
            continue;
        }
        let name = document
            .get(record.component)
            .ok_or_else(|| invalid("The wall paneling group is missing"))?
            .name
            .clone();
        let layout = reopen(document, &record)?;
        return Ok(Some(SavedPaneling {
            id: PanelingEditId {
                component: record.component,
                provenance: entity.id,
            },
            name,
            layout,
        }));
    }
    Ok(None)
}

impl PanelingRequest {
    pub fn edit_layout(
        document: &Document,
        name: impl Into<String>,
        layout: EditablePaneling,
        target: Option<PanelingEditId>,
    ) -> Result<Self, DocumentError> {
        let plan = checked_plan(document, &layout)?;
        let ids = target.unwrap_or_else(|| PanelingEditId {
            component: EntityId::new(),
            provenance: EntityId::new(),
        });
        Ok(Self {
            name: name.into(),
            component: ids.component,
            provenance: ids.provenance,
            outputs: layout
                .tiles
                .iter()
                .map(|tile| CreatedBody {
                    body: tile.body,
                    feature: tile.feature,
                })
                .collect(),
            plan,
            editable: Some(layout),
            editing: target.is_some(),
        })
    }
}

fn checked_plan(
    document: &Document,
    layout: &EditablePaneling,
) -> Result<PanelingPlan, DocumentError> {
    let draft = draft_paneling(document, layout)?;
    let Some(issue) = draft.issues.first() else {
        return Ok(draft.plan);
    };
    match issue {
        PanelingIssue::Outside(index) => Err(invalid(format!(
            "{} extends outside the wall. Trim it to the wall boundary.",
            draft.plan.pieces[*index].name()
        ))),
        PanelingIssue::Overlap { first, second, .. } => Err(invalid(format!(
            "{} overlaps {}",
            draft.plan.pieces[*first].name(),
            draft.plan.pieces[*second].name()
        ))),
        PanelingIssue::Gap(_) => Err(invalid("The layout leaves part of the wall uncovered")),
        PanelingIssue::Seam { edges, .. } => Err(invalid(format!(
            "{} cannot mate with {}",
            edges[0], edges[1]
        ))),
    }
}

fn panel_definition(
    input: &PanelingInput,
    body: EntityId,
    piece: PanelingPiece,
    grain: GrainAxis,
) -> PanelDefinition {
    let (u, v) = input.plane.axes();
    PanelDefinition {
        output: BodyOutput { body },
        source: PanelSource::Rectangle {
            stock: input.stock,
            plane: input.plane,
            origin: std::array::from_fn(|i| {
                length(input.origin_mm[i] + u[i] * piece.u_mm + v[i] * piece.v_mm)
            }),
            length: length(piece.cover_length_mm),
            width: length(piece.cover_width_mm),
        },
        grain,
        edges: PanelEdges::default(),
        oversize: None,
    }
}

fn reopen(document: &Document, record: &PanelingRecord) -> Result<EditablePaneling, DocumentError> {
    verify_receipts(record)?;
    let layout = match &record.layout {
        Some(layout) => layout.clone(),
        None => legacy_layout(document, record)?,
    };
    let index =
        crate::hierarchy::Index::new(document).map_err(|error| invalid(error.to_string()))?;
    for (entry, tile) in record.pieces.iter().zip(&layout.tiles) {
        let entity = document
            .get(entry.body)
            .ok_or_else(|| invalid("A piece from the saved layout is missing"))?;
        let expected = panel_definition(
            &layout.input,
            entry.body,
            entry.piece,
            tile.turn.grain(record.grain),
        );
        let current = read_panel(document, entry.feature)?;
        let group = index
            .parent(entry.body)
            .map_err(|error| invalid(error.to_string()))?;
        let EntityData::Part { features, .. } = &entity.data else {
            return Err(invalid("A piece from the saved layout is no longer a Part"));
        };
        let positioned_separately = features.iter().any(|id| {
            matches!(document.get(*id).map(|feature| &feature.data),
                Some(EntityData::Feature { definition, suppressed: false, .. })
                    if [crate::model::TRANSFORM_TYPE, crate::model::ALIGN_TYPE, crate::model::SCALE_TYPE]
                        .contains(&definition.type_id.as_str()))
        });
        if !same_panel(&current, &expected)
            || group != Some(record.component)
            || positioned_separately
            || panel_suppressed(document, entry.feature)
        {
            return Err(invalid(format!(
                "“{}” was changed outside its paneling layout. Restore the recorded placement before editing the layout",
                entity.name
            )));
        }
    }
    Ok(layout)
}

fn panel_suppressed(document: &Document, id: EntityId) -> bool {
    matches!(
        document.get(id).map(|entity| &entity.data),
        Some(EntityData::Feature {
            suppressed: true,
            ..
        })
    )
}

fn same_panel(current: &PanelDefinition, expected: &PanelDefinition) -> bool {
    if current == expected {
        return true;
    }
    // Recover older records whose world origin was reconstructed by
    // subtracting then re-adding a saved local offset.
    let PanelSource::Rectangle {
        origin: old_origin, ..
    } = &current.source
    else {
        return false;
    };
    let mut matched = expected.clone();
    let PanelSource::Rectangle { origin, .. } = &mut matched.source else {
        return false;
    };
    for (old, value) in old_origin.iter().zip(origin) {
        match (old, &*value) {
            (
                crate::constraint_sketch::Dimension::Literal { value: a, unit: aa },
                crate::constraint_sketch::Dimension::Literal { value: b, unit: bb },
            ) if aa == bb && (a - b).abs() <= 1e-7 => *value = old.clone(),
            _ => return false,
        }
    }
    current == &matched
}

fn legacy_layout(
    document: &Document,
    record: &PanelingRecord,
) -> Result<EditablePaneling, DocumentError> {
    use crate::constraint_sketch::Dimension::Literal;
    let first = record
        .pieces
        .first()
        .ok_or_else(|| invalid("The saved layout has no pieces"))?;
    let panel = read_panel(document, first.feature)?;
    let PanelSource::Rectangle { plane, origin, .. } = panel.source else {
        return Err(invalid(
            "The saved layout no longer consists of rectangular panels",
        ));
    };
    let (u, v) = plane.axes();
    let mut origin_mm = [0.; 3];
    for (i, coordinate) in origin.into_iter().enumerate() {
        let Literal { value, unit } = coordinate else {
            return Err(invalid(
                "The older layout no longer has a fixed world placement",
            ));
        };
        if unit != "mm" {
            return Err(invalid(
                "The older layout no longer has a millimeter placement",
            ));
        }
        origin_mm[i] = value - u[i] * first.piece.u_mm - v[i] * first.piece.v_mm;
    }
    let [width_mm, height_mm] = record.pieces.iter().fold([0_f64; 2], |[w, h], entry| {
        let piece = entry.piece;
        [
            w.max(piece.u_mm + piece.cover_length_mm),
            h.max(piece.v_mm + piece.cover_width_mm),
        ]
    });
    let input = PanelingInput {
        stock: record.stock,
        plane,
        origin_mm,
        width_mm,
        height_mm,
        stagger: false,
    };
    let cover = paneling_stock_cover(document, &input)?;
    let tiles = record
        .pieces
        .iter()
        .map(|entry| PanelingTile {
            body: entry.body,
            feature: entry.feature,
            ..tile_from_piece(entry.piece, cover)
        })
        .collect();
    Ok(EditablePaneling { input, tiles })
}

pub(super) fn prepare_editable(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    request: &PanelingRequest,
    layout: &EditablePaneling,
) -> Result<ModelPrepared, CommandError> {
    let document = session.document();
    let plan = checked_plan(document, layout)?;
    if plan != request.plan {
        return Err(error("Paneling stock changed. Rebuild the layout preview"));
    }
    let previous: Option<PanelingRecord> = if request.editing {
        let entity = document
            .get(request.provenance)
            .ok_or_else(|| error("The saved layout was removed"))?;
        let EntityData::Extension { definition, .. } = &entity.data else {
            return Err(error("The saved layout was replaced"));
        };
        let record: PanelingRecord = parse(definition, PANELING_KIND)?;
        if record.component != request.component {
            return Err(error("The saved layout targets a different wall group"));
        }
        reopen(document, &record)?;
        Some(record)
    } else {
        if request.component == request.provenance
            || [request.component, request.provenance]
                .into_iter()
                .any(|id| id.is_nil() || document.get(id).is_some())
        {
            return Err(error(
                "A new layout needs separate wall and layout identities",
            ));
        }
        None
    };
    let old_pieces: BTreeMap<_, _> = previous
        .iter()
        .flat_map(|record| &record.pieces)
        .map(|piece| (piece.body, piece))
        .collect();
    let mut edits = Vec::new();
    let mut hierarchy = document.hierarchy().clone();
    if previous.is_none() {
        let mut group = Entity::new(&request.name, EntityData::Assembly { instances: vec![] });
        group.id = request.component;
        edits.push(Mutation::Insert(group));
        let parent = hierarchy.active_component.unwrap_or(document.id());
        hierarchy
            .members
            .entry(parent)
            .or_default()
            .push(request.component);
    }
    let members = hierarchy.members.entry(request.component).or_default();
    let kept: BTreeSet<_> = layout.tiles.iter().map(|tile| tile.body).collect();
    for piece in old_pieces
        .values()
        .filter(|piece| !kept.contains(&piece.body))
    {
        edits.extend(remove_tile(document, piece)?);
        members.retain(|id| *id != piece.body && *id != piece.feature);
    }
    let mut records = Vec::with_capacity(layout.tiles.len());
    for ((tile, &piece), output) in layout.tiles.iter().zip(&plan.pieces).zip(&request.outputs) {
        let grain = tile.turn.grain(plan.grain);
        let panel = panel_definition(&plan.input, tile.body, piece, grain);
        let name = piece_name(&request.name, piece);
        if let Some(old) = old_pieces.get(&tile.body) {
            if tile.feature != old.feature {
                return Err(error("An existing piece keeps its panel feature identity"));
            }
            let mut feature = document
                .get(tile.feature)
                .ok_or_else(|| error("The existing panel feature is missing"))?
                .clone();
            let old_name = old
                .generated_name
                .clone()
                .unwrap_or_else(|| piece_name(&request.name, old.piece));
            if feature.name == format!("{old_name} feature") {
                feature.name = format!("{name} feature");
            }
            feature.data = EntityData::Feature {
                definition: panel.definition()?,
                inputs: panel.inputs(),
                suppressed: false,
            };
            edits.push(Mutation::Replace(feature));
            let mut body_edits = Vec::new();
            if previous
                .as_ref()
                .is_some_and(|record| record.stock != plan.input.stock)
            {
                body_edits.extend(restock(document, tile.body, plan.input.stock)?);
            }
            if let Some(mut entity) = document
                .get(tile.body)
                .filter(|entity| entity.name == old_name && entity.name != name)
                .cloned()
            {
                if let Some(Mutation::Replace(body)) = body_edits
                    .iter_mut()
                    .find(|edit| matches!(edit, Mutation::Replace(body) if body.id == tile.body))
                {
                    body.name.clone_from(&name);
                } else {
                    entity.name.clone_from(&name);
                    body_edits.push(Mutation::Replace(entity));
                }
            }
            edits.extend(body_edits);
        } else {
            edits.extend(panel_entities(
                document,
                output,
                &name,
                &panel,
                plan.input.stock,
            )?);
            members.extend([tile.body, tile.feature]);
        }
        records.push(RecordedPiece {
            body: tile.body,
            feature: tile.feature,
            piece,
            grain: Some(grain),
            generated_name: Some(name),
        });
    }
    let record = PanelingRecord {
        component: request.component,
        stock: plan.input.stock,
        grain: plan.grain,
        pieces: records,
        layout: Some(layout.clone()),
        stock_at_apply: Some(paneling_stock(document, &plan.input)?),
    };
    let mut provenance = Entity::new(
        "Paneling layout provenance",
        EntityData::Extension {
            definition: definition(PANELING_KIND, &record)?,
            inputs: vec![],
        },
    );
    provenance.id = request.provenance;
    edits.push(if previous.is_some() {
        Mutation::Replace(provenance)
    } else {
        Mutation::Insert(provenance)
    });
    edits.push(Mutation::SetHierarchy(hierarchy));
    Ok(ModelPrepared {
        prepared: session.prepare(Request {
            expected_revision,
            actor,
            label: if previous.is_some() {
                "Edit paneling layout"
            } else {
                "Create paneling layout"
            }
            .into(),
            edits,
        })?,
        outputs: request.outputs.clone(),
    })
}

fn piece_name(wall: &str, piece: PanelingPiece) -> String {
    let wall = &wall[..wall.floor_char_boundary(960)];
    format!(
        "{wall} · course {} · panel {}",
        piece.course, piece.position
    )
}

fn remove_tile(document: &Document, piece: &RecordedPiece) -> Result<Vec<Mutation>, CommandError> {
    let edits = remove_panel(document, piece.feature, piece.body)?;
    let ids: BTreeSet<_> = edits
        .iter()
        .filter_map(|edit| match edit {
            Mutation::Remove(id) => Some(*id),
            _ => None,
        })
        .collect();
    let plain = document.get(piece.body).is_some_and(|entity| {
        matches!(&entity.data, EntityData::Part { features, .. } if features.as_slice() == [piece.feature])
    });
    if !plain
        || document.entities().any(|entity| {
            !ids.contains(&entity.id)
                && entity
                    .references()
                    .iter()
                    .any(|link| ids.contains(&link.target))
        })
    {
        let name = document
            .get(piece.body)
            .map_or("The panel", |entity| entity.name.as_str());
        return Err(error(format!(
            "“{name}” has dependent work. Remove its dependencies before removing it from the layout"
        )));
    }
    Ok(edits)
}

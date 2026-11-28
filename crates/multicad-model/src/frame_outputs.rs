//! Frame fabrication outputs (CAD-443): cope wrap templates, bar nesting,
//! the cutting sheet and per-member STEP for tube-laser CAM. All of them
//! start from the measured member cut list and its cut groups, whose
//! marks (`M1`, `M2`, …) follow the member cut list schedule.
use crate::{CutGroup, MemberRecord, Model, ModelError, error, group_cuts};
use multicad_core::{
    document::{Document, EntityId},
    materials::{self, StockKind},
};

mod cope_pdf;
mod cope_template;
mod nesting;
pub use cope_pdf::{REFERENCE_BAND_MM, TEMPLATE_PAGE_MM, cut_line, template_pages, templates_pdf};
pub use cope_template::{CopeSample, CopeTemplate, TABLE_STEP_DEG, TEMPLATE_SAMPLES};
pub use nesting::{DEFAULT_KERF_MM, NestPiece, NestedBar, StockNesting, nest};

/// The mark of the cut group at `index` in [`group_cuts`] order.
pub fn cut_group_mark(index: usize) -> String {
    format!("M{}", index + 1)
}

/// The mark of the cut group holding `part`.
pub fn mark_of(groups: &[CutGroup], part: EntityId) -> Option<String> {
    groups
        .iter()
        .position(|g| g.parts.contains(&part))
        .map(cut_group_mark)
}

/// A profile stock's bar length and saw kerf (None: the default).
fn stock_bar(document: &Document, stock: EntityId) -> Result<(f64, Option<f64>), ModelError> {
    let entity = document
        .get(stock)
        .ok_or_else(|| error(Some(stock), "The member stock is missing"))?;
    match materials::read(entity).map_err(|e| error(Some(stock), e))? {
        Some(materials::LibraryDefinition::Stock(materials::Stock {
            specification:
                StockKind::Profile {
                    length_mm,
                    saw_kerf_mm,
                    ..
                },
            ..
        })) => Ok((length_mm, saw_kerf_mm)),
        _ => Err(error(Some(stock), "Members need profile stock")),
    }
}

/// Nest cut members into bars, one plan per stock in first-use order.
pub fn nest_records(
    document: &Document,
    records: &[MemberRecord],
) -> Result<Vec<StockNesting>, ModelError> {
    let groups = group_cuts(records);
    let mut stocks: Vec<EntityId> = vec![];
    for r in records {
        if !stocks.contains(&r.stock) {
            stocks.push(r.stock);
        }
    }
    stocks
        .into_iter()
        .map(|stock| {
            let (bar, kerf) = stock_bar(document, stock)?;
            let mine: Vec<&MemberRecord> = records.iter().filter(|r| r.stock == stock).collect();
            let pieces = mine
                .iter()
                .map(|r| NestPiece {
                    part: r.part,
                    name: r.name.clone(),
                    mark: mark_of(&groups, r.part).unwrap_or_default(),
                    length_mm: r.length_mm,
                })
                .collect();
            Ok(nest(
                stock,
                mine[0].stock_name.clone(),
                mine[0].designation.clone(),
                bar,
                kerf,
                pieces,
            ))
        })
        .collect()
}

impl Model {
    /// Bar nesting of every member, per stock, with each stock's kerf.
    pub fn bar_nesting(&self, document: &Document) -> Result<Vec<StockNesting>, ModelError> {
        nest_records(document, &self.member_cut_list(document)?)
    }
    /// Every cope template with its cut-group mark.
    pub fn marked_cope_templates(
        &self,
        document: &Document,
    ) -> Result<Vec<(CopeTemplate, String)>, ModelError> {
        let groups = group_cuts(&self.member_cut_list(document)?);
        Ok(self
            .cope_templates(document)?
            .into_iter()
            .map(|t| {
                let mark = mark_of(&groups, t.part).unwrap_or_default();
                (t, mark)
            })
            .collect())
    }
}

//! Frame fabrication outputs (CAD-443): cope wrap templates, bar nesting,
//! the cutting sheet and per-member STEP for tube-laser CAM. All of them
//! start from the measured member cut list and its cut groups, whose
//! marks (`M1`, `M2`, …) follow the member cut list schedule.
use crate::{CutGroup, Model, ModelError, group_cuts};
use multicad_core::document::{Document, EntityId};

mod cope_pdf;
mod cope_template;
pub use cope_pdf::{REFERENCE_BAND_MM, TEMPLATE_PAGE_MM, cut_line, template_pages, templates_pdf};
pub use cope_template::{CopeSample, CopeTemplate, TABLE_STEP_DEG, TEMPLATE_SAMPLES};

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

impl Model {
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

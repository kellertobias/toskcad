use multicad_core::{
    document::{Document, EntityId},
    model::{self, PanelSource},
    parameters::EvaluatedParameters,
    references::{AnalyticGeometry, TopologyElement, TopologyKind},
};
use std::{cell::OnceCell, collections::BTreeMap};

/// A band covers a named, surviving outside face of the finished panel solid.
pub(super) struct PanelBands<'a> {
    document: &'a Document,
    parameters: &'a OnceCell<Option<EvaluatedParameters>>,
    sources: BTreeMap<EntityId, [bool; 4]>,
}

impl<'a> PanelBands<'a> {
    pub(super) fn new(
        document: &'a Document,
        parameters: &'a OnceCell<Option<EvaluatedParameters>>,
    ) -> Self {
        Self {
            document,
            parameters,
            sources: BTreeMap::new(),
        }
    }

    pub(super) fn covers(&mut self, face: &TopologyElement) -> bool {
        if face.key.kind != TopologyKind::Face
            || !matches!(face.geometry, Some(AnalyticGeometry::Plane { .. }))
        {
            return false;
        }
        let mut sides = face.origins.iter().filter_map(|origin| {
            let edge = match origin.role.as_str() {
                "panel.u_start" => 0,
                "panel.u_end" => 1,
                "panel.v_start" => 2,
                "panel.v_end" => 3,
                _ => return None,
            };
            Some((origin.source, edge))
        });
        let Some((source, edge)) = sides.next() else {
            return false;
        };
        if sides.any(|other| other != (source, edge)) {
            return false;
        }
        self.sources.entry(source).or_insert_with(|| {
            panel_bands(self.document, self.parameters, source).unwrap_or_default()
        })[edge]
    }
}

fn panel_bands(
    document: &Document,
    parameters: &OnceCell<Option<EvaluatedParameters>>,
    feature: EntityId,
) -> Option<[bool; 4]> {
    let panel = model::read_panel(document, feature).ok()?;
    if matches!(panel.source, PanelSource::Carcass { .. }) {
        let parameters = parameters
            .get_or_init(|| multicad_core::parameters::evaluate(document).ok())
            .as_ref()?;
        let resolved = model::resolve_panel(document, parameters, &panel).ok()?;
        Some(resolved.edges.map(|edge| edge.is_some()))
    } else {
        Some(panel.edges.bands().map(|edge| edge.is_some()))
    }
}

/// Give the sealed strip a contrasting, smooth finish derived from the panel color.
pub(super) fn finish([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let light = 3 * u16::from(r) + 6 * u16::from(g) + u16::from(b) >= 1280;
    let finish = if light { [72, 49, 31] } else { [195, 164, 129] };
    let [red, green, blue] = std::array::from_fn(|i| [r, g, b][i].midpoint(finish[i]));
    [red, green, blue, a]
}

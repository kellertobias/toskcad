//! A weld mark lives on the exposed thickness edge, never on a cutting path.
use super::{Document, EntityId, Model, SheetLayout, flange_guide, model};
use crate::sheet_forming::FlatFrame;
use model::{SheetDefinition, WeldEdge};

#[derive(Clone, Debug, PartialEq)]
pub struct SheetWeldPath {
    pub flange: usize,
    pub seam: WeldEdge,
    pub flat_mm: [[f64; 2]; 2],
    pub world_mm: Vec<[f64; 3]>,
}

impl SheetLayout {
    pub(crate) fn weld_paths(&self, source: &SheetDefinition) -> Vec<SheetWeldPath> {
        let mut paths = Vec::new();
        for placed in &self.flanges {
            let flange = &placed.flange;
            let authored = &source.flanges[flange.index];
            for weld in source.welds.iter().filter(|w| w.matches(authored)) {
                let guide = flange_guide(self, placed);
                let frame = FlatFrame::flange(placed, 0.);
                let length = flange.developed_mm(self.thickness_mm, self.k_factor);
                let width = placed.width;
                let (flat, world_mm) = match weld.seam {
                    WeldEdge::Tip => (
                        [[0., length], [width, length]],
                        vec![
                            guide.point_mm(guide.leg[1], 0.),
                            guide.point_mm(guide.leg[1], width),
                        ],
                    ),
                    edge => {
                        let x = if edge == WeldEdge::Start { 0. } else { width };
                        (
                            [[x, 0.], [x, length]],
                            guide
                                .section
                                .iter()
                                .map(|&p| guide.point_mm(p, x))
                                .collect(),
                        )
                    }
                };
                paths.push(SheetWeldPath {
                    flange: flange.index,
                    seam: weld.seam,
                    flat_mm: flat.map(|p| frame.point(p)),
                    world_mm,
                });
            }
        }
        paths
    }
}

impl Model {
    pub fn sheet_weld_paths(&self, document: &Document) -> Vec<(EntityId, Vec<SheetWeldPath>)> {
        self.final_sheet_layouts(document)
            .filter_map(|(part, layout)| {
                let sheet = model::read_sheet(document, layout.forming_feature).ok()?;
                (!sheet.welds.is_empty()).then(|| (part, layout.weld_paths(&sheet)))
            })
            .collect()
    }
}

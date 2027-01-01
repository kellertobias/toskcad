use super::*;
use crate::localization::{localized_format, text};
use model::{EtchSide, SheetEtching, SheetWeld, WeldEdge};

impl SheetPanel {
    pub(in crate::modeling) fn for_marks(
        document: &Document,
        target: EntityId,
    ) -> Result<(EntityId, Self), String> {
        let (feature, sheet) = Self::flange_source(document, target)?;
        let part = sheet.output.body;
        let name = document
            .get(part)
            .ok_or("Select a current sheet part")?
            .name
            .clone();
        let mut panel = Self::new(document, name);
        panel.existing = Some(feature);
        panel.feature = feature;
        panel.body = part;
        panel.marks_source = Some(sheet);
        Ok((feature, panel))
    }
}

fn toggle<T: Copy + Eq>(ui: &mut egui::Ui, list: &mut Vec<T>, entry: T, label: &str) -> bool {
    let mut checked = list.contains(&entry);
    if !ui.checkbox(&mut checked, label).changed() {
        return false;
    }
    if checked {
        list.push(entry)
    } else {
        list.retain(|e| *e != entry)
    }
    true
}

pub(super) fn show(ui: &mut egui::Ui, document: &Document, sheet: &mut SheetDefinition) -> bool {
    let mut changed = false;
    controls::form_section(ui, "Welded edges", None);
    if sheet.flanges.is_empty() {
        ui.small(text("Add a flange to mark a welded edge."));
    } else {
        ui.small(text(
            "Start and end follow the bend around the sides. The tip is the free edge.",
        ));
        for (i, flange) in sheet.flanges.iter().enumerate() {
            ui.push_id(("seam", i), |ui| {
                ui.strong(match flange.reference() {
                    FlangeReference::Edge => localized_format!(
                        "Flange {} · edge {}",
                        "Flansch {} · Kante {}",
                        i + 1,
                        flange.edge + 1
                    ),
                    FlangeReference::SketchLine { sketch, .. } => localized_format!(
                        "Flange {} · {}",
                        "Flansch {} · {}",
                        i + 1,
                        document.get(sketch).map_or("?", |e| e.name.as_str())
                    ),
                });
                ui.horizontal_wrapped(|ui| {
                    for (edge, label) in [
                        (WeldEdge::Start, "Start"),
                        (WeldEdge::Tip, "Free edge"),
                        (WeldEdge::End, "End"),
                    ] {
                        changed |= toggle(
                            ui,
                            &mut sheet.welds,
                            SheetWeld::new(flange, edge),
                            text(label),
                        );
                    }
                });
            });
        }
    }
    controls::form_section(ui, "Laser etching", None);
    ui.small(text("Choose a sketch and its marked sides. Front faces the thickness direction. Back is the base face."));
    let mut sketches: Vec<_> = document
        .entities()
        .filter(|e| matches!(e.data, EntityData::Sketch { .. }))
        .collect();
    sketches.sort_by_key(|e| (&e.name, e.id));
    if sketches.is_empty() {
        ui.small(text(
            "Draw a sketch on the sheet first. Open strokes are allowed.",
        ));
    }
    egui::ScrollArea::vertical()
        .id_salt("etch-sketches")
        .max_height(240.)
        .show(ui, |ui| {
            for sketch in sketches {
                ui.push_id(sketch.id, |ui| {
                    ui.label(&sketch.name);
                    ui.horizontal_wrapped(|ui| {
                        for (side, label) in
                            [(EtchSide::Front, "Front"), (EtchSide::Back, "Back side")]
                        {
                            changed |= toggle(
                                ui,
                                &mut sheet.etchings,
                                SheetEtching {
                                    sketch: sketch.id,
                                    side,
                                },
                                text(label),
                            );
                        }
                    });
                });
            }
        });
    ui.small(text(
        "These marks leave the solid unchanged. Open Fold/Unfold to review the paths.",
    ));
    changed
}

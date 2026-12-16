use super::*;
use crate::{
    localization::text,
    viewport::{PickFilter, PickOptions},
};
use multicad_core::parameters::{EvaluatedParameters, evaluate};

pub(super) struct Fields {
    pub(super) walls: Vec<EntityId>,
    slab: Option<EntityId>,
    height: DimensionField,
    drop: DimensionField,
    tiled: bool,
    size: [DimensionField; 2],
    offset: [DimensionField; 2],
    recessed: bool,
    recess: [DimensionField; 2],
}
impl Fields {
    pub(super) fn new() -> Result<Self, String> {
        Ok(Self {
            walls: vec![],
            slab: None,
            height: mm(2400.)?,
            drop: mm(300.)?,
            tiled: false,
            size: [mm(600.)?, mm(600.)?],
            offset: [mm(0.)?, mm(0.)?],
            recessed: false,
            recess: [mm(20.)?, mm(40.)?],
        })
    }
    pub(super) fn existing(c: model::CeilingDefinition) -> Result<Self, String> {
        let mut fields = Self::new()?;
        fields.walls = c.walls;
        fields.slab = c.upper_slab;
        let distance = DimensionField::from_dimension(&c.distance, "mm")?;
        if fields.slab.is_some() {
            fields.drop = distance;
        } else {
            fields.height = distance;
        }
        if let Some(g) = c.grid {
            fields.tiled = true;
            fields.size = structural::pair(&g.size)?;
            fields.offset = structural::pair(&g.offset)?;
        }
        if let Some(r) = c.recess {
            fields.recessed = true;
            fields.recess = structural::pair(&[r.width, r.depth])?;
        }
        Ok(fields)
    }
    pub(super) fn reset_room(&mut self) {
        self.walls.clear();
        self.slab = None;
    }
    pub(super) fn pick(
        &mut self,
        doc: &Document,
        revision: u64,
        params: &EvaluatedParameters,
        level: Option<EntityId>,
        view: TerminationViewport<'_>,
    ) -> bool {
        if !view.clicked {
            return false;
        }
        let (Some(level), Some(scene), Some(pointer)) = (
            level,
            view.scene
                .filter(|s| s.stamp().document == doc.id() && s.stamp().revision == revision),
            view.pointer.filter(|p| view.rect.contains(*p)),
        ) else {
            return false;
        };
        let Some(hit) = scene.pick_screen_with(
            view.camera,
            view.rect,
            pointer,
            PickOptions {
                filter: PickFilter::Faces,
                include_hidden: false,
                section: view.section,
            },
        ) else {
            return false;
        };
        let rooms = model::ceiling_rooms(doc, params, level);
        let selected = if let Some(wall) = crate::modeling::opening::wall_of_part(doc, hit.instance)
        {
            let mut choices = rooms.keys().filter(|w| w.contains(&wall));
            let first = choices.next();
            if choices.next().is_some() {
                return false;
            }
            first.cloned()
        } else {
            model::slabs(doc)
                .filter_map(|s| model::read_slab(doc, s.id).ok())
                .find(|s| s.output.body == hit.instance && rooms.contains_key(&s.room_walls))
                .map(|s| s.room_walls)
        };
        if let Some(walls) = selected
            && walls != self.walls
        {
            self.walls = walls;
            self.slab = None;
            return true;
        }
        false
    }
    pub(super) fn definition(
        &self,
        doc: &Document,
        level: Option<EntityId>,
        body: EntityId,
    ) -> Result<model::CeilingDefinition, String> {
        if self.walls.is_empty() {
            return Err("Choose a closed room or click its wall".into());
        }
        let source = model::CeilingDefinition {
            output: BodyOutput { body },
            level: level.ok_or("Choose a level")?,
            walls: self.walls.clone(),
            upper_slab: self.slab,
            distance: if self.slab.is_some() {
                self.drop.resolve(doc)?
            } else {
                self.height.resolve(doc)?
            },
            grid: if self.tiled {
                Some(model::CeilingGrid {
                    size: [self.size[0].resolve(doc)?, self.size[1].resolve(doc)?],
                    offset: [self.offset[0].resolve(doc)?, self.offset[1].resolve(doc)?],
                })
            } else {
                None
            },
            recess: if self.recessed {
                Some(model::CeilingRecess {
                    width: self.recess[0].resolve(doc)?,
                    depth: self.recess[1].resolve(doc)?,
                })
            } else {
                None
            },
        };
        source
            .resolve(doc, &evaluate(doc).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        Ok(source)
    }
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        doc: &Document,
        level: Option<EntityId>,
    ) -> bool {
        let (Some(level), Ok(params)) = (level, evaluate(doc)) else {
            ui.small(text("Choose a level"));
            return false;
        };
        let rooms = model::ceiling_rooms(doc, &params, level);
        let label = |ids: &[EntityId]| {
            ids.iter()
                .filter_map(|id| doc.get(*id))
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>()
                .join(" + ")
        };
        let mut changed = false;
        if self.walls.is_empty() && rooms.len() == 1 {
            self.walls = rooms.keys().next().unwrap().clone();
            changed = true;
        }
        ui.label(text("Room"));
        controls::inspector_combo(ui, "ceiling-room")
            .selected_text(if self.walls.is_empty() {
                text("Choose a room").to_string()
            } else {
                label(&self.walls)
            })
            .show_ui(ui, |ui| {
                for walls in rooms.keys() {
                    if ui
                        .selectable_value(&mut self.walls, walls.clone(), label(walls))
                        .changed()
                    {
                        self.slab = None;
                        changed = true;
                    }
                }
            });
        let slab = rooms
            .get(&self.walls)
            .and_then(|r| model::ceiling_upper_slab(doc, &params, level, r));
        changed |= ui
            .radio_value(&mut self.slab, None, text("Height above floor"))
            .changed();
        if let Some(id) = slab {
            changed |= ui
                .radio_value(&mut self.slab, Some(id), text("Drop below slab"))
                .changed();
        } else {
            ui.add_enabled(
                false,
                egui::RadioButton::new(false, text("Drop below slab")),
            );
            ui.small(if rooms.is_empty() {
                text("Draw a closed room first.")
            } else if self.walls.is_empty() {
                text("Choose a closed room or click its wall")
            } else {
                text("No structural slab covers this room.")
            });
        }
        changed |= if self.slab.is_some() {
            self.drop.show(
                ui,
                text("Drop"),
                text("Distance down from the slab underside"),
            )
        } else {
            self.height.show(
                ui,
                text("Height"),
                text("Distance up from the finished floor"),
            )
        };
        changed |= ui.checkbox(&mut self.tiled, text("Tile grid")).changed();
        if self.tiled {
            changed |= structural::fields(
                ui,
                &mut self.size,
                [text("Tile width"), text("Tile length")],
            );
            changed |= structural::fields(ui, &mut self.offset, [text("Grid X"), text("Grid Y")]);
            ui.small(text(
                "Offsets from the lower left. Tile sizes include a 2 mm joint.",
            ));
        }
        changed |= ui
            .checkbox(&mut self.recessed, text("Perimeter recess"))
            .changed();
        if self.recessed {
            changed |= structural::fields(
                ui,
                &mut self.recess,
                [text("Gap width"), text("Recess depth")],
            );
        }
        changed
    }
}

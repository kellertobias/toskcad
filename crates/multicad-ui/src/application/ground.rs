//! Project-wide grade reference. A draft belongs to just one project and
//! applies as one transaction, including all of its local earthworks.
use super::*;
use crate::{localization::text, numeric_field::NumericField};
use multicad_core::model::{self, GradePatch, GroundDefinition};

pub(super) struct Editor {
    ground: GroundDefinition,
    exists: bool,
    revision: u64,
    channel: Channel,
    selected: usize,
    error: Option<String>,
}

fn field(ui: &mut egui::Ui, label: &str, value: &mut f64, min: f64) {
    NumericField::new(label, "mm")
        .id(ui.make_persistent_id(label))
        .value(ui, value, min..=1e7);
}

impl Editor {
    fn grade_controls(&mut self, ui: &mut egui::Ui) {
        field(ui, "Ground elevation", &mut self.ground.elevation_mm, -1e7);
        ui.small(text("Ground extends across the site. Changing its elevation leaves levels and walls in place."));
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong(text("Local grades"));
            if ui.button(text("Add grade")).clicked() {
                let x = self
                    .ground
                    .patches
                    .iter()
                    .map(|p| p.center_mm[0] + p.half_size_mm[0])
                    .reduce(f64::max)
                    .map_or(0., |right| right + 2500.);
                self.selected = self.ground.patches.len();
                self.ground.patches.push(GradePatch {
                    center_mm: [x, 0.],
                    half_size_mm: [2000., 1500.],
                    rise_mm: 300.,
                });
            }
        });
        if self.ground.patches.is_empty() {
            ui.small(text(
                "Add a local grade to raise or lower a rectangular area.",
            ));
            return;
        }
        let count = self.ground.patches.len();
        let name = |index: usize| format!("{} {}", text("Grade"), index + 1);
        ui.horizontal(|ui| {
            controls::inspector_combo(ui, "grade-selector")
                .selected_text(name(self.selected))
                .show_ui(ui, |ui| {
                    for i in 0..count {
                        ui.selectable_value(&mut self.selected, i, name(i));
                    }
                });
            if ui.button(text("Remove grade")).clicked() {
                self.ground.patches.remove(self.selected);
                self.selected = self.selected.min(count.saturating_sub(2));
            }
        });
        let Some(patch) = self.ground.patches.get_mut(self.selected) else {
            return;
        };
        ui.push_id(self.selected,|ui|{
            for (i,key) in ["Center X","Center Y"].into_iter().enumerate(){field(ui,key,&mut patch.center_mm[i],-1e7);}
            for (i,key) in ["Grade width","Grade depth"].into_iter().enumerate(){
                let mut size=2.*patch.half_size_mm[i];
                field(ui,key,&mut size,1.);
                patch.half_size_mm[i]=size*0.5;
            }
            field(ui,"Rise or drop",&mut patch.rise_mm,-1e7);
            ui.small(text("A positive value raises the center. A negative value lowers it. The outer slopes meet the surrounding ground."));
            let (r,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),78.),egui::Sense::hover());
            let y=r.center().y;
            let peak=y-17.*patch.rise_mm.signum() as f32;
            let at=|t:f32,y|egui::pos2(r.left()+t*r.width(),y);
            ui.painter().line_segment([at(0.,y),at(1.,y)],egui::Stroke::new(1.,ui.visuals().weak_text_color()));
            ui.painter().add(egui::Shape::line(vec![at(0.,y),at(0.1,y),at(0.3,peak),at(0.7,peak),at(0.9,y),at(1.,y)],egui::Stroke::new(2.,egui::Color32::from_rgb(115,193,142))));
            ui.painter().text(at(0.5,peak-2.),egui::Align2::CENTER_BOTTOM,format!("{:.1} mm",self.ground.elevation_mm+patch.rise_mm),egui::FontId::proportional(12.),ui.visuals().text_color());
        });
    }
}
impl Application {
    pub(super) fn edit_ground(&mut self, channel: Channel) -> Result<(), String> {
        if self.mode != Mode::Model || self.current().pending_edits() {
            return Err("Finish the current edit before setting ground".into());
        }
        let session = &self.current().session;
        let current = model::ground(session.document()).map_err(|e| e.to_string())?;
        self.current_mut().ground_editor = Some(Editor {
            revision: session.revision(),
            channel,
            exists: current.is_some(),
            ground: current.map_or(
                GroundDefinition {
                    elevation_mm: 0.,
                    patches: vec![],
                },
                |(_, g)| g,
            ),
            selected: 0,
            error: None,
        });
        Ok(())
    }
    pub(super) fn show_ground(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.current_mut().ground_editor.take() else {
            return;
        };
        let dialog = controls::modal(ctx, "architectural-ground", "Site ground", |ui| {
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 190.).max(90.))
                .show(ui, |ui| {
                    editor.grade_controls(ui);
                    if let Some(error) = &editor.error {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui.button(text("Apply ground")).clicked() {
                    return Some(true);
                }
                if ui.button(text("Cancel")).clicked() {
                    ui.close();
                }
                if editor.exists && ui.button(text("Remove ground")).clicked() {
                    return Some(false);
                }
                None
            })
            .inner
        });
        if dialog.should_close() {
            return;
        }
        if let Some(save) = dialog.inner {
            let session = &mut self.current_mut().session;
            let result = model::prepare_ground(
                session,
                editor.revision,
                Actor::local(editor.channel),
                save.then_some(&editor.ground),
            )
            .and_then(|prepared| session.commit(prepared));
            match result {
                Ok(_) => {
                    ctx.request_repaint();
                    return;
                }
                Err(e) => editor.error = Some(e.to_string()),
            }
        }
        self.current_mut().ground_editor = Some(editor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn landscaping_editor_applies_cancels_and_removes_only_the_project_ground() {
        let mut h = super::super::ui_harness::Harness::new(Document::new("Site").unwrap());
        h.click_label("Architecture");
        h.click_label("Landscaping");
        h.click_label("Ground");
        h.click_label("Add grade");
        assert_eq!(h.revision(), 0);
        h.click_label("Apply ground");
        let read = |app: &Application| model::ground(app.current().session.document()).unwrap();
        let original = read(&h.app).unwrap();
        assert_eq!(original.1.height_at([0., 0.]), 300.);
        h.click_label("Ground");
        h.click_label("Remove grade");
        h.key(egui::Key::Escape);
        assert_eq!(read(&h.app).unwrap(), original);
        h.click_label("Ground");
        h.click_label("Remove ground");
        assert!(read(&h.app).is_none());
        assert_eq!(h.revision(), 2);
    }
}

//! View-local focus. Saving and exporting always retain the complete source.
use super::*;
use crate::{localization::text, viewport::SceneFeed};

#[derive(Default)]
pub(super) struct Focus {
    document: Option<EntityId>,
    active: Option<EntityId>,
    requested: Option<Option<EntityId>>,
    large: bool,
    fit: bool,
}

fn initial_focus(document: &Document) -> Option<EntityId> {
    // The historic desktop budget is a useful point to start with one deck.
    // Small projects retain their usual presentation and no initial picker.
    if document
        .entities()
        .filter(|e| {
            matches!(
                e.data,
                EntityData::Instance { .. } | EntityData::Feature { .. }
            )
        })
        .nth(4096)
        .is_none()
    {
        return None;
    }
    let level = model::levels(document).min_by_key(|e| (&e.name, e.id));
    if let Some(level) = level
        && model::submodel_roots(document, level.id).is_ok()
    {
        return Some(level.id);
    }
    document
        .hierarchy()
        .members
        .get(&document.id())?
        .iter()
        .copied()
        .find(|&id| {
            document.get(id).is_some_and(|e| {
                matches!(e.data, EntityData::Assembly { .. } | EntityData::Group {})
            }) && model::submodel_roots(document, id).is_ok()
        })
}

impl SketchEditor {
    pub(crate) fn sync_submodel(&mut self, session: &Session, feed: &mut SceneFeed, whole: bool) {
        let doc = session.document();
        if self.submodel.document != Some(doc.id()) {
            let focus = initial_focus(doc);
            self.submodel = Focus {
                document: Some(doc.id()),
                requested: focus.map(Some),
                large: focus.is_some(),
                ..Default::default()
            };
        }
        if self.submodel.active.is_some_and(|id| doc.get(id).is_none()) {
            self.submodel.requested = Some(None);
        }
        if let Some(next) = self.submodel.requested.take()
            && self.submodel.active != next
        {
            self.submodel.active = next;
            self.submodel.fit = true;
            self.solid.clear();
            self.tree_selection.clear();
            self.tree_scene_stamp = None;
            self.selected = None;
            self.whole_sketch = None;
            self.occurrence = None;
            self.element = None;
            self.constraints.clear_geometry_selection();
            self.profiles.clear();
            self.reset_profile_clicks();
            self.visibility.clear();
            if let Some(id) = next {
                if self.focused_level(doc) {
                    self.architecture.sync(doc, session.revision());
                    self.architecture.recall.level = next;
                    self.model.set_architecture_level(next);
                } else {
                    self.tree.reveal_row(doc, id);
                    self.tree.set_expanded(id, true);
                }
            }
        }
        let focus = if whole { None } else { self.submodel.active };
        feed.set_focus(focus);
        self.model.submodel = focus;
        if !whole && self.submodel.fit && feed.is_current(doc.id(), session.revision()) {
            self.submodel.fit = false;
            self.home_requested = true;
        }
    }

    pub(super) fn focused_level(&self, document: &Document) -> bool {
        self.submodel
            .active
            .and_then(|id| document.get(id))
            .is_some_and(|e| matches!(e.data, EntityData::Extension { .. }))
    }

    pub(super) fn queue_submodel(&mut self, ui: &egui::Ui, next: Option<EntityId>) {
        if self.has_pending_edits() || self.measurement.active() || self.editing {
            return;
        }
        self.submodel.requested = Some(next);
        ui.ctx().request_repaint();
    }

    pub(super) fn submodel_bar(&mut self, ui: &mut egui::Ui, session: &Session) {
        let doc = session.document();
        let current = self.submodel.active;
        let selected = self
            .tree_selection
            .first()
            .copied()
            .filter(|id| self.tree_selection.len() == 1 && Some(*id) != current)
            .and_then(|id| doc.get(id))
            .filter(|e| matches!(e.data, EntityData::Group {} | EntityData::Assembly { .. }));
        if !self.submodel.large && current.is_none() && selected.is_none() {
            return;
        }
        let enabled = !self.has_pending_edits() && !self.measurement.active() && !self.editing;
        ui.add_enabled_ui(enabled, |ui| {
            let width = ui.available_width();
            if self.submodel.large || current.is_some() {
                ui.small(text("Working view"));
                let mut next = current;
                let label = current.and_then(|id| doc.get(id)).map_or(text("Whole project"), |e| e.name.as_str());
                egui::ComboBox::from_id_salt("submodel-focus").width(width).truncate()
                    .selected_text(label).show_ui(ui, |ui| {
                        ui.set_max_width(width);
                        ui.selectable_value(&mut next, None, text("Whole project"));
                        let mut levels: Vec<_> = model::levels(doc).collect();
                        levels.sort_by_key(|e| (&e.name, e.id));
                        if !levels.is_empty() {
                            ui.separator();
                            ui.small(text("Levels"));
                            for level in levels {
                                ui.push_id(level.id, |ui| {
                                    ui.selectable_value(&mut next, Some(level.id), level.name.as_str());
                                });
                            }
                        }
                        if let Some(members) = doc.hierarchy().members.get(&doc.id()) {
                            ui.separator();
                            for source in members.iter().filter_map(|id| doc.get(*id)).filter(|e|
                                matches!(e.data, EntityData::Group {} | EntityData::Assembly { .. })) {
                                ui.push_id(source.id, |ui| {
                                    ui.selectable_value(&mut next, Some(source.id), source.name.as_str());
                                });
                            }
                        }
                    });
                if current.is_some() && ui.add_sized([width, 25.], egui::Button::new(text("Show whole project"))).clicked() {
                    next = None;
                }
                if next != current {
                    self.queue_submodel(ui, next);
                }
            }
            if let Some(entry) = selected
                && ui.add_sized([width, 25.], egui::Button::new(text("Focus submodel")))
                    .on_hover_text(text("Evaluate only this submodel and its dependencies. The whole project stays editable."))
                    .clicked()
            {
                self.queue_submodel(ui, Some(entry.id));
            }
        });
    }
}

impl SketchEditor {
    pub(crate) fn accept_inclusion(&mut self, doc: &Document, group: EntityId) {
        self.accept_model_outputs(Vec::new(), "Include file", true);
        self.tree_selection.insert(group);
        self.tree.reveal_row(doc, group);
        self.tree.set_expanded(group, true);
        if self.submodel.active.is_some() {
            self.submodel.requested =
                Some(model::submodel_roots(doc, group).is_ok().then_some(group));
        } else if !self.submodel.large
            && let Some(level) = initial_focus(doc)
        {
            self.submodel.large = true;
            self.submodel.requested = Some(Some(level));
        }
    }
}

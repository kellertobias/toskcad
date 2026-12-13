use super::*;
use crate::icons::{self, Icon};

impl Workspace {
    fn pair(&self) -> Option<[OccurrencePath; 2]> {
        let mut paths = self.selected.iter();
        Some([paths.next()?.clone(), paths.next()?.clone()])
    }
    pub(super) fn link(&self) -> Option<usize> {
        let [a, b] = self.pair()?;
        self.study
            .rigid_links
            .iter()
            .position(|pair| pair.contains(&a) && pair.contains(&b))
    }
    pub(super) fn select(&mut self, path: Option<OccurrencePath>, multi: bool) {
        if let Some(path) = path {
            if self.connecting && self.selected.len() == 1 && !self.selected.contains(&path) {
                self.selected.insert(path);
                if let Some(pair) = self.pair()
                    && self.link().is_none()
                {
                    self.study.rigid_links.push(pair);
                }
                self.connecting = false;
            } else if multi {
                if !self.selected.remove(&path) {
                    if self.selected.len() == 2 {
                        self.selected.clear();
                    }
                    self.selected.insert(path);
                }
            } else {
                self.selected = BTreeSet::from([path]);
            }
            if self.view == View::Connections
                && let Some(part) = self.single()
                && let Some(check) = self
                    .study
                    .connections
                    .iter()
                    .find(|c| c.markers.contains(part))
                && self.connection.link.as_ref() != Some(&check.link)
            {
                self.connection.load(check.link.clone(), &self.study);
            } else if let Some(i) = self.link() {
                self.connection
                    .load(self.study.rigid_links[i].clone(), &self.study);
            }
        } else {
            self.selected.clear();
            self.connecting = false;
        }
    }
    pub(super) fn strip(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("force-tools").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| self.actions(ui));
        });
    }

    fn actions(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = 4.;
        let part = self.single().cloned();
        let fixed = part.as_ref().is_some_and(|p| self.study.fixed.contains(p));
        let adjustable = part
            .as_ref()
            .is_some_and(|p| self.study.inputs.contains_key(p));
        let action = |ui: &mut egui::Ui, icon, label: &str, enabled: bool| {
            ui.add_enabled_ui(enabled, |ui| icons::labeled_button(ui, icon, text(label)))
                .inner
        };
        if action(
            ui,
            Icon::SketchConstraint,
            if fixed { "Unfix part" } else { "Fix part" },
            part.is_some(),
        )
        .on_disabled_hover_text(text("Select one part."))
        .clicked()
            && let Some(p) = part.clone()
        {
            if fixed {
                self.study.fixed.remove(&p);
            } else {
                self.study.fixed.insert(p);
            }
        }
        let link = self.link();
        if action(
            ui,
            Icon::Link,
            if self.connecting {
                "Cancel link"
            } else if link.is_some() {
                "Disconnect"
            } else {
                "Connect rigidly"
            },
            !self.selected.is_empty(),
        )
        .on_hover_text(text("Select a second part to create a rigid connection."))
        .on_disabled_hover_text(text("Select a part to connect."))
        .clicked()
        {
            if let Some(i) = link {
                self.disconnect(i);
            } else if let Some(pair) = self.pair() {
                self.study.rigid_links.push(pair);
            } else {
                self.connecting = !self.connecting;
            }
        }
        let label = if adjustable {
            "Reset adjustable"
        } else {
            "Mark adjustable"
        };
        let adjust = action(ui, Icon::Materials, label, part.is_some())
            .on_hover_text(text(
                "Adjust this part’s mass, density and applied force in the study. Reset removes these overrides.",
            ))
            .on_disabled_hover_text(text("Select one part."));
        if adjust.clicked()
            && let Some(p) = part
        {
            if adjustable {
                self.study.inputs.remove(&p);
            } else {
                self.study.inputs.entry(p).or_default();
                self.view = View::Adjust;
            }
        }
        ui.separator();
        for (view, name) in [
            (View::Adjust, "Adjust forces"),
            (View::Balance, "Balance"),
            (View::Connections, "Connections"),
            (View::Deformation, "Deformation"),
            (View::Table, "Load table"),
        ] {
            ui.selectable_value(&mut self.view, view, text(name));
        }
    }

    pub(super) fn tree(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        scene: Option<&Scene>,
        tree: &mut crate::model_tree::ModelTree,
        can_edit: bool,
    ) {
        if let Some(model) = scene.and_then(Scene::model_evaluation) {
            tree.set_consumed_bodies(&model.consumed_bodies);
        }
        let row = |p: &OccurrencePath| p.members.last().copied().unwrap_or(p.root);
        let selected: BTreeSet<_> = self.selected.iter().map(row).collect();
        if std::mem::take(&mut self.reveal)
            && let Some(path) = self.single()
        {
            tree.reveal_row(session.document(), row(path));
        }
        let events = crate::model_tree::source_panel(ui)
            .show(ui, |ui| {
                crate::theme::sidebar_buttons(ui);
                tree.show_study(ui, session, &selected, can_edit)
            })
            .inner;
        if let Some(error) = events.error {
            self.notice = Some(error);
        }
        let Some(next) = events.selection else { return };
        if next.is_empty() {
            self.select(None, false);
            return;
        }
        let Some(info) = scene.and_then(Scene::assembly_evaluation) else {
            return;
        };
        // A definition can represent several mounted copies. Never select one
        // by receipt order or change all of them on a single click.
        let id = *next
            .difference(&selected)
            .next()
            .unwrap_or_else(|| next.first().unwrap());
        let mut candidates = info.leaves.iter().filter(|l| {
            self.names.contains_key(&l.path)
                && (row(&l.path) == id
                    || l.component == id
                    || l.path.root == id
                    || l.path.members.contains(&id))
        });
        let Some(leaf) = candidates.next() else {
            self.select(None, false);
            self.notice = Some(text("Select a part in the current study.").into());
            return;
        };
        if candidates.next().is_some() {
            self.select(None, false);
            self.notice =
                Some(text("Select a specific part in the viewport or expand the assembly.").into());
            return;
        }
        self.notice = None;
        self.select(Some(leaf.path.clone()), next.len() > 1);
    }
}
pub(super) fn multiple(ui: &egui::Ui) -> bool {
    ui.input(|i| i.modifiers.shift || i.modifiers.command)
}

use super::*;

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

fn view(id: &str) -> Option<View> {
    Some(match id {
        "force-adjust" => View::Adjust,
        "force-balance" => View::Balance,
        "force-connections" => View::Connections,
        "force-deformation" => View::Deformation,
        "force-table" => View::Table,
        _ => return None,
    })
}

impl super::super::Workspace {
    pub(in crate::application) fn enabled(&self, id: &str) -> bool {
        self.analysis == super::super::Analysis::Body
            && match id {
                "force-fix" | "force-adjustable" => self.body.single().is_some(),
                "force-link" => !self.body.selected.is_empty(),
                _ => view(id).is_some(),
            }
    }

    pub(in crate::application) fn active(&self, id: &str) -> bool {
        let body = &self.body;
        self.enabled(id)
            && match id {
                "force-fix" => body.single().is_some_and(|p| body.study.fixed.contains(p)),
                "force-adjustable" => body
                    .single()
                    .is_some_and(|p| body.study.inputs.contains_key(p)),
                "force-link" => body.connecting || body.link().is_some(),
                _ => view(id) == Some(body.view),
            }
    }

    pub(in crate::application) fn hint(&self, id: &str) -> &'static str {
        text(match id {
            _ if self.analysis != super::super::Analysis::Body => {
                "Choose Body loads to use the Forces ribbon."
            }
            "force-link" if !self.enabled(id) => "Select a part to connect.",
            _ if !self.enabled(id) => "Select one part.",
            "force-fix" => "Toggle the selected part’s fixed support.",
            "force-link" if self.body.connecting => "Cancel link",
            "force-link" if self.body.link().is_some() => "Disconnect",
            "force-link" if self.body.selected.len() == 2 => "Connect rigidly",
            "force-link" => "Select a second part to create a rigid connection.",
            "force-adjustable" => {
                "Adjust this part’s mass, density and applied force in the study. Reset removes these overrides."
            }
            "force-adjust" => "Change acceleration, loads and mass.",
            "force-balance" => "Inspect the center of mass and tipping moment.",
            "force-connections" => "Inspect loads on connections.",
            "force-deformation" => "Show displacement as a color scale.",
            _ => "Compare loads in a table.",
        })
    }

    pub(in crate::application) fn ribbon(
        &self,
        registry: &crate::registry::Registry,
    ) -> crate::registry::Registry {
        // Keep command names stable when a selected part changes a toggle's caption.
        let tools = crate::registry::FORCE_TOOLS
            .iter()
            .map(|(id, _, _)| {
                let mut tool = *registry.tool(id).expect("registered Forces tool");
                if self.active(id) {
                    tool.label = match *id {
                        "force-fix" => "Unfix part",
                        "force-link" if self.body.connecting => "Cancel link",
                        "force-link" => "Disconnect",
                        "force-adjustable" => "Reset adjustable",
                        _ => tool.label,
                    };
                }
                tool
            })
            .collect();
        crate::registry::Registry {
            tools,
            workspaces: vec![],
        }
    }

    pub(in crate::application) fn invoke(&mut self, id: &str) {
        let body = &mut self.body;
        if let Some(view) = view(id) {
            body.view = view;
            return;
        }
        if id == "force-link" {
            if let Some(i) = body.link() {
                body.disconnect(i);
            } else if let Some(pair) = body.pair() {
                body.study.rigid_links.push(pair);
            } else {
                body.connecting = !body.connecting;
            }
        } else if let Some(p) = body.single().cloned() {
            if id == "force-fix" {
                if !body.study.fixed.remove(&p) {
                    body.study.fixed.insert(p);
                }
            } else if id == "force-adjustable" && body.study.inputs.remove(&p).is_none() {
                body.study.inputs.entry(p).or_default();
                body.view = View::Adjust;
            }
        }
    }
}

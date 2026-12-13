use super::*;
use multicad_core::constraint_sketch::CurveKind;
use std::collections::BTreeSet;

impl SketchEditor {
    pub(crate) fn command_operation(
        &mut self,
        session: &Session,
        tool: crate::sketch_operations::OperationTool,
        args: &[&str],
        channel: Channel,
    ) -> Result<(), String> {
        let (_, source) = self.command_source(session)?;
        let panel = crate::sketch_operations::Panel::from_command(
            tool,
            args,
            self.constraints.selection(),
        )?;
        let request = panel.request(&source, self.constraints.selection())?;
        self.begin_operation(tool)?;
        self.operations = panel;
        self.prepare_operation_from(session, request, channel)
    }

    pub(crate) fn command_path(
        &mut self,
        session: &Session,
        resources: &multicad_core::project_file::ProjectResources,
        points: &[[f64; 2]],
        closed: bool,
        channel: Channel,
    ) -> Result<(), String> {
        self.model.command_path(session, points, closed)?;
        self.preview_model(session, resources, channel)
    }

    pub(crate) fn select_command_hits(&mut self, hits: Vec<crate::viewport::Hit>) {
        self.cancel();
        self.selected = None;
        self.whole_sketch = None;
        self.editing = false;
        self.solid.select_command_hits(hits);
        self.tree_selection = self.solid.selected_ids();
    }

    pub(crate) fn pick_sources(
        &mut self,
        session: &Session,
        scene: Option<&crate::viewport::Scene>,
        selection: &BTreeSet<EntityId>,
    ) -> Result<(), String> {
        if selection.iter().any(|id| {
            matches!(
                session.document().get(*id).map(|e| &e.data),
                Some(EntityData::Part { .. } | EntityData::Instance { .. })
            )
        }) {
            let scene =
                scene.ok_or("Wait for a current scene before selecting model occurrences")?;
            self.solid.clone().select_source_entities(
                session.document(),
                session.revision(),
                scene,
                selection,
            )?;
        }
        if self.editing {
            self.finish()?;
        }
        self.handle_tree_events(
            session,
            scene,
            crate::model_tree::TreeEvents {
                selection: Some(selection.clone()),
                ..Default::default()
            },
        );
        if &self.tree_selection != selection {
            return Err("Selection is unavailable for the current tool".into());
        }
        Ok(())
    }

    fn command_source(&self, session: &Session) -> Result<(EntityId, Source), String> {
        let id = self
            .selected
            .filter(|_| self.editing)
            .ok_or("Open a sketch first with open-sketch NAME")?;
        let (source, _, _) = self
            .read_source(session.document(), id, session.revision())
            .map_err(|e| e.to_string())?;
        Ok((id, source))
    }

    pub(crate) fn list_sketch_targets(
        &self,
        session: &Session,
        kind: &str,
    ) -> Result<String, String> {
        let (_, source) = self.command_source(session)?;
        let mut rows = Vec::new();
        if matches!(kind, "entities" | "points") {
            rows.extend(
                source
                    .sketch
                    .points
                    .iter()
                    .enumerate()
                    .map(|(i, p)| format!("point {} · {}", i + 1, p.id)),
            );
        }
        if matches!(kind, "entities" | "curves") {
            rows.extend(source.sketch.curves.iter().enumerate().map(|(i, c)| {
                let name = match c.kind {
                    CurveKind::Line { .. } => "Line",
                    CurveKind::Circle { .. } => "Circle",
                    CurveKind::Arc { .. } => "Arc",
                    CurveKind::BSpline { .. } => "Spline",
                };
                format!("curve {} · {name} · {}", i + 1, c.id)
            }));
        }
        if matches!(kind, "entities" | "constraints") {
            rows.extend(
                source
                    .sketch
                    .constraints
                    .iter()
                    .enumerate()
                    .map(|(i, c)| format!("constraint {} · {} · {:?}", i + 1, c.id, c.kind)),
            );
        }
        Ok(if rows.is_empty() {
            "No matching sketch items".into()
        } else {
            rows.join("\n")
        })
    }

    pub(crate) fn pick_sketch_targets(
        &mut self,
        session: &Session,
        kind: &str,
        names: &str,
    ) -> Result<String, String> {
        let (id, source) = self.command_source(session)?;
        let mut selection = Vec::new();
        for token in names.split(',').map(str::trim) {
            let (category, token) = if kind == "mixed" {
                token
                    .split_once(':')
                    .ok_or("Use pick mixed point:1,point:2,curve:3")?
            } else {
                (kind, token)
            };
            let select = |(i, key): (usize, EntityId)| {
                (token == key.to_string() || token == (i + 1).to_string()).then_some(key)
            };
            let matched = match category {
                "point" => source
                    .sketch
                    .points
                    .iter()
                    .map(|p| p.id)
                    .enumerate()
                    .find_map(select),
                "curve" => source
                    .sketch
                    .curves
                    .iter()
                    .map(|c| c.id)
                    .enumerate()
                    .find_map(select),
                "constraint" if kind == "constraint" => source
                    .sketch
                    .constraints
                    .iter()
                    .map(|c| c.id)
                    .enumerate()
                    .find_map(select),
                _ => return Err("Choose points or curves for mixed selections".into()),
            }
            .ok_or_else(|| format!("Unknown {category} '{token}'. Try list entities."))?;
            if selection.contains(&matched) {
                return Err("Repeated sketch selection".into());
            }
            selection.push(matched);
        }
        if kind == "constraint" && selection.len() != 1 {
            return Err("Select one constraint at a time".into());
        }
        self.tool = None;
        self.clear_drawing_progress();
        self.constraints.follow_element(session, id, self.element);
        self.constraints.select_command_constraint(None);
        self.profiles.clear();
        self.reset_profile_clicks();
        self.element = None;
        if kind == "constraint" {
            let selected = selection[0];
            let constraint = source
                .sketch
                .constraints
                .iter()
                .find(|c| c.id == selected)
                .unwrap();
            self.constraints.clear_geometry_selection();
            self.shape = None;
            self.constraints.select_command_constraint(Some(selected));
            self.sketch_sidebar.tab = sketch_tree::SidebarTab::Constraints;
            return Ok(format!(
                "Selected constraint {selected} · {:?}",
                constraint.kind
            ));
        }
        for (i, key) in selection.iter().enumerate() {
            self.element = source
                .sketch
                .curves
                .iter()
                .any(|c| c.id == *key)
                .then_some(*key);
            self.constraints.select_geometry(*key, self.element, i != 0);
        }
        self.select_element_of_hit(
            session.document(),
            id,
            self.element,
            if kind == "point" {
                selection.last().copied()
            } else {
                None
            },
        );
        Ok(format!("Selected {} {kind} item(s)", selection.len()))
    }

    pub(crate) fn command_constraint(
        &mut self,
        session: &Session,
        args: &[&str],
        channel: Channel,
    ) -> Result<String, String> {
        let (id, mut source) = self.command_source(session)?;
        self.constraints.follow_element(session, id, self.element);
        self.constraints
            .edit_by_command(session, id, &mut source, args)?;
        let edit = multicad_solver::prepare_canonical_edit(
            session,
            session.revision(),
            Actor::local(channel),
            id,
            source,
            self.evaluated.as_ref(),
        )
        .map_err(|e| e.to_string())?;
        if edit.preview.is_none() {
            return Err("Constraint conflicts with the current sketch or cannot be solved".into());
        }
        self.constraints
            .accept_edit(session, id, edit, "Apply constraints")?;
        self.sketch_sidebar.tab = sketch_tree::SidebarTab::Constraints;
        Ok("Constraint preview ready. Type apply or discard.".into())
    }

    pub(crate) fn constraint_command(
        &mut self,
        session: &mut Session,
        command: crate::registry::Command,
    ) -> Result<Option<String>, String> {
        use crate::registry::Command;
        if !self.editing || !self.constraints.dirty() {
            return Ok(None);
        }
        let result = match command {
            Command::Apply => {
                self.constraints.apply(session)?;
                "Constraints applied"
            }
            Command::Discard => {
                self.constraints.discard();
                "Constraint draft discarded"
            }
            Command::Preview if self.constraints.preview_document().is_some() => {
                "Constraint preview ready"
            }
            Command::Preview => return Err("No valid constraint preview".into()),
            _ => return Ok(None),
        };
        Ok(Some(result.into()))
    }
}

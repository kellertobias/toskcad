//! Text selection resolves the complete request before changing any selection.
use super::*;
use crate::viewport::Scene;
use multicad_core::{project_file::ContentHash, references::TopologyKind};
use std::collections::BTreeSet;

fn unique<T>(mut matches: impl Iterator<Item = T>, name: &str) -> Result<T, String> {
    let found = matches
        .next()
        .ok_or_else(|| format!("No match for '{name}'. Use list to find names and IDs."))?;
    if matches.next().is_some() {
        return Err(format!(
            "Ambiguous name '{name}'. Use list and supply the exact ID."
        ));
    }
    Ok(found)
}

fn entity<'a>(doc: &'a Document, kind: &str, name: &str) -> Result<&'a Entity, String> {
    let candidates = doc.entities().filter(|e| match kind {
        "owner" => matches!(
            e.data,
            EntityData::Instance { .. } | EntityData::Part { .. }
        ),
        "entity" => true,
        _ => format!("{:?}", e.data.kind()).eq_ignore_ascii_case(kind),
    });
    let matching: Vec<_> = candidates
        .filter(|e| e.id.to_string() == name || e.name.eq_ignore_ascii_case(name))
        .collect();
    if let Some(exact) = matching.iter().find(|e| e.id.to_string() == name) {
        return Ok(*exact);
    }
    unique(matching.into_iter(), name)
}

fn current_scene(project: &Project) -> Result<&Scene, String> {
    let doc = project.session.document();
    let scene = project
        .scene
        .visible()
        .filter(|_| {
            project
                .scene
                .is_current(doc.id(), project.session.revision())
        })
        .ok_or("Wait for the current model before selecting geometry")?;
    if !scene.is_full_model()
        || scene
            .model_evaluation()
            .is_none_or(|m| ContentHash::document(doc).ok() != Some(m.source_hash))
    {
        return Err("Selection requires the full native model for this revision".into());
    }
    Ok(scene)
}

fn topology(text: &str) -> Option<TopologyKind> {
    match text {
        "faces" | "face" => Some(TopologyKind::Face),
        "edges" | "edge" => Some(TopologyKind::Edge),
        "vertices" | "vertex" => Some(TopologyKind::Vertex),
        _ => None,
    }
}

impl Application {
    fn list_targets(&self, args: &[&str]) -> Result<String, String> {
        let p = self.current();
        let doc = p.session.document();
        let rows: Vec<_> = match args {
            ["projects"] => self
                .projects
                .iter()
                .enumerate()
                .map(|(i, project)| {
                    format!("#{} · {} · {}", i + 1, project.title(), project.local_id)
                })
                .collect(),
            ["entities" | "constraints" | "curves" | "points"] => {
                return p.sketch.list_sketch_targets(&p.session, args[0]);
            }
            [kind, tail @ ..] if topology(kind).is_some() && !tail.is_empty() => {
                let owner = entity(doc, "owner", &tail.join(" "))?.id;
                let scene = current_scene(p)?;
                if !scene.displays_instance(owner) {
                    return Err("Choose a visible part or instance".into());
                }
                let snapshot = scene
                    .topology_snapshot(owner)
                    .ok_or("No native topology available")?;
                snapshot
                    .elements
                    .iter()
                    .filter(|e| Some(e.key.kind) == topology(kind))
                    .map(|e| {
                        let roles = e
                            .origins
                            .iter()
                            .map(|o| o.role.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        format!(
                            "pick {} {owner} {} · {roles}",
                            format!("{:?}", e.key.kind).to_lowercase(),
                            e.key.ordinal
                        )
                    })
                    .collect()
            }
            [
                kind @ ("sketches" | "parts" | "instances" | "features" | "all" | "planes"
                | "groups"),
            ] => {
                let filter = if *kind == "sketches" {
                    "sketch"
                } else {
                    kind.trim_end_matches('s')
                };
                doc.entities()
                    .filter(|e| {
                        filter == "all"
                            || format!("{:?}", e.data.kind()).eq_ignore_ascii_case(filter)
                    })
                    .map(|e| format!("{:?} · {} · {}", e.data.kind(), e.name, e.id))
                    .collect()
            }
            _ => return Err("Try help list for available selections".into()),
        };
        Ok(if rows.is_empty() {
            "No matching items".into()
        } else {
            rows.join("\n")
        })
    }

    pub(super) fn select_command(
        &mut self,
        action: &str,
        args: &[&str],
        channel: Channel,
    ) -> Result<(), String> {
        if action == "list" {
            self.message = self.list_targets(args)?;
            self.command_history_open = true;
            return Ok(());
        }
        let query = args.join(" ");
        if query.is_empty() {
            return Err(format!("Type help {action} for the required arguments"));
        }
        if action == "use-project" {
            let index = unique(
                self.projects
                    .iter()
                    .enumerate()
                    .filter(|(i, p)| {
                        query == format!("#{}", i + 1)
                            || p.local_id.to_string() == query
                            || p.session.document().id().to_string() == query
                            || p.title().eq_ignore_ascii_case(&query)
                            || p.display_name().eq_ignore_ascii_case(&query)
                    })
                    .map(|(i, _)| i),
                &query,
            )?;
            self.activate_project(index);
            self.message = format!("Active project · {}", self.current().title());
            return Ok(());
        }
        let sketch_only = action == "constrain"
            || action == "pick"
                && matches!(
                    args.first(),
                    Some(&("point" | "curve" | "constraint" | "mixed"))
                );
        if sketch_only && self.mode != Mode::Sketch {
            return Err("Open a sketch first with open-sketch NAME".into());
        }
        if self.current().pending_edits() {
            return Err("Apply or discard pending edits before changing selection".into());
        }
        let p = self.current_mut();
        let doc = p.session.document();
        self.message = match action {
            "open-sketch" => {
                let sketch = entity(doc, "sketch", &query)?;
                p.sketch.open_at(doc, sketch.id, p.session.revision())?;
                let message = format!("Editing {}", sketch.name);
                self.mode = Mode::Sketch;
                self.tab = 0;
                message
            }
            "edit-feature" => {
                let feature = entity(doc, "feature", &query)?;
                p.sketch.begin_feature_edit(
                    &p.session,
                    &p.resources,
                    &p.scene,
                    feature.id,
                    channel,
                )?;
                let message = format!("Editing {}", feature.name);
                self.mode = Mode::Model;
                self.tab = 0;
                message
            }
            "constrain" => p.sketch.command_constraint(&p.session, args, channel)?,
            "pick" => match args {
                [
                    kind @ ("curve" | "point" | "constraint" | "mixed"),
                    rest @ ..,
                ] => p
                    .sketch
                    .pick_sketch_targets(&p.session, kind, &rest.join(" "))?,
                [kind, rest @ ..] if topology(kind).is_some() => {
                    let (number, name) = rest
                        .split_last()
                        .ok_or("Supply an owner and topology ordinal")?;
                    let owner = entity(doc, "owner", &name.join(" "))?.id;
                    let ordinal = number
                        .parse::<u32>()
                        .map_err(|_| "Use the ordinal printed by list")?;
                    let scene = current_scene(p)?;
                    let hit = scene.command_hit(owner, topology(kind).unwrap(), ordinal)?;
                    p.sketch.select_command_hit(hit);
                    self.mode = Mode::Model;
                    format!("Selected {kind} {ordinal} on {owner}")
                }
                [
                    kind @ ("part" | "instance" | "feature" | "plane" | "group" | "sketch"
                    | "entity"),
                    rest @ ..,
                ] => {
                    let ids = rest
                        .join(" ")
                        .split(',')
                        .map(|name| entity(doc, kind, name.trim()).map(|e| e.id))
                        .collect::<Result<BTreeSet<_>, _>>()?;
                    let scene = p
                        .scene
                        .visible()
                        .filter(|_| p.scene.is_current(doc.id(), p.session.revision()))
                        .cloned();
                    p.sketch.pick_sources(&p.session, scene.as_deref(), &ids)?;
                    self.mode = Mode::Model;
                    format!("Selected {} source item(s)", ids.len())
                }
                _ => {
                    return Err(
                        "Use pick part NAME, pick face OWNER ORDINAL or pick curve 1".into(),
                    );
                }
            },
            _ => return Err("Unknown selection action".into()),
        };
        Ok(())
    }
}

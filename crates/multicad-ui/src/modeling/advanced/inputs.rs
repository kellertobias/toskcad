//! Current solved choices are supplied by the host; authored lists retain order.
use super::*;
use crate::icons::{Icon, mini_button};
#[derive(Default)]
pub(super) struct Inputs {
    pub profiles: Vec<ProfileSource>,
    pub path: Option<SketchPathSource>,
    choices: Vec<ProfileSource>,
    paths: Vec<SketchPathSource>,
}
pub(super) fn profile_label(
    document: &Document,
    p: &ProfileSource,
    choices: &[ProfileSource],
) -> String {
    let ordinal = choices
        .iter()
        .filter(|choice| choice.sketch == p.sketch)
        .position(|choice| choice == p)
        .map_or_else(
            || "saved profile".into(),
            |index| format!("profile {}", index + 1),
        );
    format!(
        "{} · {} ({} boundary curves)",
        document
            .get(p.sketch)
            .map_or("Missing sketch", |e| e.name.as_str()),
        ordinal,
        p.region.outer.curves.len()
    )
}
pub(super) fn curve_label(document: &Document, sketch: EntityId, id: EntityId) -> String {
    if let Ok(path) = model::spatial::read(document, sketch)
        && let Some(i) = path.segments.iter().position(|curve| curve.id == id)
    {
        return format!(
            "{} {}",
            crate::localization::text(if path.segments[i].through.is_some() {
                "Arc"
            } else {
                "Line"
            }),
            i + 1
        );
    }
    let source = document.get(sketch).and_then(|e| {
        if let multicad_core::document::EntityData::Sketch { definition, .. } = &e.data {
            multicad_core::constraint_sketch::source::Source::from_definition(definition).ok()
        } else {
            None
        }
    });
    source
        .and_then(|source| source.sketch.curves.iter().position(|curve| curve.id == id))
        .map_or_else(
            || format!("Saved curve {}", &id.to_string()[..8]),
            |index| format!("Curve {}", index + 1),
        )
}
pub(super) fn initial_seam(document: &Document, p: &ProfileSource) -> Option<EntityId> {
    // Read identity/creation order only. Geometric choices still come solely
    // from the host's current solved presentations, never authored coordinates.
    let authored = document.get(p.sketch).and_then(|e| {
        if let multicad_core::document::EntityData::Sketch { definition, .. } = &e.data {
            multicad_core::constraint_sketch::source::Source::from_definition(definition).ok()
        } else {
            None
        }
    });
    authored
        .and_then(|s| {
            s.sketch
                .curves
                .iter()
                .find(|c| p.region.outer.curves.contains(&c.id))
                .map(|c| c.id)
        })
        .or_else(|| p.region.outer.curves.first().copied())
}
impl Inputs {
    pub fn new(profiles: Vec<ProfileSource>, path: Option<SketchPathSource>) -> Self {
        Self {
            profiles,
            path,
            ..Default::default()
        }
    }
    pub fn set_context(&mut self, profiles: Vec<ProfileSource>, paths: Vec<SketchPathSource>) {
        self.choices = profiles;
        self.paths = paths;
    }
    pub fn choices(&self) -> &[ProfileSource] {
        &self.choices
    }
    pub fn show(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let mut changed = false;
        if self.choices.is_empty() {
            ui.small(crate::localization::text("Waiting for current solved closed-profile choices. Saved selections remain visible and editable; Native Preview validates them."));
        }
        let mut add = None;
        controls::inspector_combo(ui, "advanced-profile-choice")
            .selected_text(crate::localization::text("Section profile"))
            .show_ui(ui, |ui| {
                for (index, p) in self.choices.iter().enumerate() {
                    if ui
                        .button(profile_label(document, p, &self.choices))
                        .clicked()
                    {
                        add = Some(index);
                        ui.close();
                    }
                }
            });
        if let Some(index) = add {
            self.profiles = vec![self.choices[index].clone()];
            changed = true;
        }
        if let Some(profile) = self.profiles.first() {
            let remove = ui.push_id(("advanced-section", 0), |ui| {
                ui.label(format!(
                    "1. {}",
                    profile_label(document, profile, &self.choices)
                ));
                ui.button(crate::localization::text("Remove section"))
                    .clicked()
            });
            if remove.inner {
                self.profiles.clear();
                changed = true;
            }
        }
        changed | self.show_path(ui, document)
    }
    pub(super) fn spatial_choice(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        loft: bool,
    ) -> bool {
        use crate::localization::text;
        let paths = document
            .entities()
            .filter(|e| model::spatial::is_sketch(&e.data))
            .filter_map(|e| {
                let sketch = model::spatial::read(document, e.id).ok()?;
                (!sketch.segments.is_empty()).then_some((e, sketch))
            })
            .collect::<Vec<_>>();
        if paths.is_empty() && (!loft || (self.paths.is_empty() && self.path.is_none())) {
            return false;
        }
        let current = self.path.as_ref().and_then(|p| {
            paths.iter().find(|(e, _)| e.id == p.sketch).map(|(e, _)| {
                if let [curve] = &p.curves[..] {
                    format!("{} · {}", e.name, curve_label(document, e.id, *curve))
                } else {
                    format!("{} · {}", e.name, p.curves.len())
                }
            })
        });
        let current = current.or_else(|| self.path.as_ref().map(|p| path_label(document, p)));
        ui.strong(text(if loft {
            "Loft centerline"
        } else {
            "3D sketch path"
        }));
        let before = self.path.clone();
        controls::inspector_combo(ui, "spatial-path")
            .selected_text(current.unwrap_or_else(|| {
                text(if loft {
                    "No centerline"
                } else {
                    "Choose 3D sketch"
                })
                .into()
            }))
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut self.path,
                    None,
                    text(if loft { "No centerline" } else { "Clear path" }),
                );
                for (e, sketch) in &paths {
                    ui.selectable_value(
                        &mut self.path,
                        Some(sketch.path(e.id)),
                        format!("{} · {}", e.name, sketch.segments.len()),
                    );
                    if sketch.segments.len() > 1 {
                        ui.indent(e.id, |ui| {
                            for curve in &sketch.segments {
                                ui.selectable_value(
                                    &mut self.path,
                                    Some(SketchPathSource {
                                        sketch: e.id,
                                        curves: vec![curve.id],
                                    }),
                                    curve_label(document, e.id, curve.id),
                                );
                            }
                        });
                    }
                }
                if loft {
                    for path in self.paths.iter().filter(|p| !is_boundary(p, &self.choices)) {
                        ui.selectable_value(
                            &mut self.path,
                            Some(path.clone()),
                            path_label(document, path),
                        );
                    }
                }
            });
        if loft && self.path.is_some() {
            ui.small(text(
                "Use profile centers for planar sections or cylinder axes for a curved connection.",
            ));
        }
        before != self.path
    }
    fn show_path(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        ui.separator();
        let spatial_change = self.spatial_choice(ui, document, false);
        if self.path.as_ref().is_some_and(|p| {
            document
                .get(p.sketch)
                .is_some_and(|e| model::spatial::is_sketch(&e.data))
        }) {
            return spatial_change;
        }
        ui.strong(crate::localization::text("Ordered path segments"));
        ui.small(crate::localization::text(
            "Use an open chain of straight lines from one sketch in their authored direction.",
        ));
        let mut changed = spatial_change | self.show_path_chains(ui, document);
        let mut add = None;
        controls::inspector_combo(ui, "advanced-path-choice")
            .selected_text(crate::localization::text("Add path segment"))
            .show_ui(ui, |ui| {
                for (index, p) in self.paths.iter().enumerate() {
                    let [curve] = p.curves.as_slice() else {
                        continue;
                    };
                    let valid = self.path.as_ref().is_none_or(|selected| {
                        selected.sketch == p.sketch
                            && selected.curves.len() < SketchPathSource::MAX_SEGMENTS
                            && !selected.curves.contains(curve)
                    });
                    let label = format!(
                        "{} · {}",
                        document
                            .get(p.sketch)
                            .map_or("Missing path sketch", |e| e.name.as_str()),
                        curve_label(document, p.sketch, *curve)
                    );
                    if ui.add_enabled(valid, egui::Button::new(label)).clicked() {
                        add = Some(index);
                        ui.close();
                    }
                }
            });
        if let Some(index) = add {
            let candidate = &self.paths[index];
            if let Some(path) = &mut self.path {
                path.curves.push(candidate.curves[0]);
            } else {
                self.path = Some(candidate.clone());
            }
            changed = true;
        }
        if let Some(path) = &mut self.path {
            let mut remove = None;
            let mut reorder = None;
            for (index, curve) in path.curves.iter().enumerate() {
                ui.push_id(("path-segment", index), |ui| {
                    ui.label(format!(
                        "{}. {}",
                        index + 1,
                        curve_label(document, path.sketch, *curve)
                    ));
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled_ui(index > 0, |ui| {
                                mini_button(ui, Icon::ArrowUp, "Move segment earlier")
                            })
                            .inner
                            .on_hover_text(crate::localization::text("Move this segment earlier"))
                            .clicked()
                        {
                            reorder = Some((index, index - 1));
                        }
                        if ui
                            .add_enabled_ui(index + 1 < path.curves.len(), |ui| {
                                mini_button(ui, Icon::ArrowDown, "Move segment later")
                            })
                            .inner
                            .on_hover_text(crate::localization::text("Move this segment later"))
                            .clicked()
                        {
                            reorder = Some((index, index + 1));
                        }
                        if ui
                            .button(crate::localization::text("Remove segment"))
                            .clicked()
                        {
                            remove = Some(index);
                        }
                    });
                });
            }
            if let Some(index) = remove {
                path.curves.remove(index);
                changed = true;
            } else if let Some((a, b)) = reorder {
                path.curves.swap(a, b);
                changed = true;
            }
            if path.curves.is_empty() {
                self.path = None;
            }
        }
        changed
    }

    fn show_path_chains(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        if !self.paths.iter().any(|path| path.curves.len() > 1) {
            return false;
        }
        let mut choice = None;
        controls::inspector_combo(ui, "advanced-path-chain")
            .selected_text(crate::localization::text("Choose connected path"))
            .show_ui(ui, |ui| {
                for (index, path) in self.paths.iter().enumerate() {
                    let [first, .., last] = path.curves.as_slice() else {
                        continue;
                    };
                    let label = format!(
                        "{} · {} → {} ({} segments)",
                        document
                            .get(path.sketch)
                            .map_or("Missing path sketch", |e| e.name.as_str()),
                        curve_label(document, path.sketch, *first),
                        curve_label(document, path.sketch, *last),
                        path.curves.len()
                    );
                    if ui
                        .add_enabled(self.path.as_ref() != Some(path), egui::Button::new(label))
                        .clicked()
                    {
                        choice = Some(index);
                        ui.close();
                    }
                }
            });
        if let Some(index) = choice {
            self.path = Some(self.paths[index].clone());
            return true;
        }
        false
    }
}

fn path_label(document: &Document, p: &SketchPathSource) -> String {
    let name = document.get(p.sketch).map_or("?", |e| &e.name);
    match p.curves.as_slice() {
        [id] => format!("{name} · {}", curve_label(document, p.sketch, *id)),
        [first, .., last] => format!(
            "{name} · {} → {}",
            curve_label(document, p.sketch, *first),
            curve_label(document, p.sketch, *last)
        ),
        [] => name.to_string(),
    }
}

impl Inputs {
    pub(super) fn loft_controls(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        loft: &mut model::LoftControls,
    ) -> bool {
        use crate::localization::text;
        use model::Continuity::*;
        let before = loft.clone();
        let changed = loft.rails.is_empty() && self.spatial_choice(ui, document, true);
        if self.path.is_none() {
            let spatial = document
                .entities()
                .filter(|e| model::spatial::is_sketch(&e.data))
                .filter_map(|e| {
                    model::spatial::read(document, e.id)
                        .ok()
                        .map(|s| s.path(e.id))
                });
            let candidates: Vec<_> = self
                .paths
                .iter()
                .filter(|p| !is_boundary(p, &self.choices))
                .cloned()
                .chain(spatial)
                .filter(|p| !loft.rails.contains(p))
                .collect();
            if !candidates.is_empty() || !loft.rails.is_empty() {
                ui.strong(text("Boundary rails"));
                let mut remove = None;
                for (i, p) in loft.rails.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if mini_button(ui, Icon::Close, "Remove rail").clicked() {
                            remove = Some(i)
                        }
                        ui.label(format!("{}. {}", i + 1, path_label(document, p)));
                    });
                }
                if let Some(i) = remove {
                    loft.rails.remove(i);
                }
                if !candidates.is_empty() && loft.rails.len() < 16 {
                    controls::inspector_combo(ui, "loft-rail")
                        .selected_text(text("Add rail"))
                        .show_ui(ui, |ui| {
                            for path in candidates {
                                if ui.button(path_label(document, &path)).clicked() {
                                    loft.rails.push(path);
                                    ui.close();
                                }
                            }
                        })
                        .response
                        .on_hover_text(text(
                            "Choose a polyline through corresponding corners in section order.",
                        ));
                }
            }
        }
        let labels = [text("Start continuity"), text("End continuity")];
        let choices = [
            (G0, text("G0 · Position only")),
            (G1, text("G1 · Tangent")),
            (G2, text("G2 · Curvature")),
        ];
        for (i, end) in loft.ends.iter_mut().enumerate() {
            ui.label(labels[i]);
            controls::inspector_combo(ui, ("loft-continuity", i))
                .selected_text(choices.iter().find(|(k, _)| k == end).unwrap().1)
                .show_ui(ui, |ui| {
                    for (k, name) in choices {
                        ui.selectable_value(end, k, name);
                    }
                });
        }
        changed || *loft != before
    }
}

fn is_boundary(path: &SketchPathSource, profiles: &[ProfileSource]) -> bool {
    profiles.iter().any(|p| {
        p.sketch == path.sketch
            && path
                .curves
                .iter()
                .all(|id| p.region.outer.curves.contains(id))
    })
}

//! Saved render scenes name canonical Parts. A checklist row controls every
//! occurrence of the same Part, including leaves in placed assemblies.
use super::*;
use crate::modeling::gizmo::math::{Point, add, dot, mul, sub};
use model::imports;
use multicad_precision::PortableMath as _;

fn available_parts(doc: &Document, scene: &Scene, exclude_aids: bool) -> BTreeMap<EntityId, bool> {
    let visible: BTreeSet<_> = scene.instances().iter().map(|item| item.id).collect();
    let mut parts = BTreeMap::new();
    let mut add_part = |id, root| {
        if let Some(part) = part_id(doc, id) {
            *parts.entry(part).or_insert(false) |= visible.contains(&root);
        }
    };
    for item in scene.reference_instances() {
        add_part(item.id, item.id);
    }
    for leaf in scene
        .assembly_evaluation()
        .into_iter()
        .flat_map(|info| &info.leaves)
    {
        add_part(leaf.component, leaf.path.root);
    }
    if exclude_aids {
        for aid in model::aid_parts(doc) {
            parts.remove(&aid);
        }
    }
    parts
}

impl Studio {
    pub(super) fn part_controls(
        &mut self,
        ui: &mut egui::Ui,
        doc: &Document,
        scene: Option<&Scene>,
    ) {
        let summary = if self.config.parts.is_empty() {
            text("Model").to_owned()
        } else {
            self.config.parts.len().to_string()
        };
        egui::CollapsingHeader::new(format!("{} · {summary}", text("Parts shown")))
            .id_salt(("render-parts", doc.id()))
            .show(ui, |ui| {
                let Some(scene) = scene else {
                    ui.small(text("No visible parts in this view"));
                    return;
                };
                let parts = available_parts(doc, scene, self.config.exclude_aids);
                let mut selected: BTreeSet<_> = if self.config.parts.is_empty() {
                    parts
                        .iter()
                        .filter_map(|(&id, &show)| show.then_some(id))
                        .collect()
                } else {
                    self.config
                        .parts
                        .iter()
                        .copied()
                        .filter(|id| parts.contains_key(id))
                        .collect()
                };
                let mut next = None;
                ui.columns(2, |cols| {
                    if controls::inspector_action(&mut cols[0], text("Show all"), !parts.is_empty())
                        .clicked()
                    {
                        next = Some(parts.keys().copied().collect());
                    }
                    if controls::inspector_action(
                        &mut cols[1],
                        text("Follow Model"),
                        !self.config.parts.is_empty(),
                    )
                    .clicked()
                    {
                        next = Some(Vec::new());
                    }
                });
                if imports::components(doc).next().is_some()
                    && controls::inspector_action(ui, text("KiCad components only"), true).clicked()
                {
                    let components: Vec<_> = imports::components(doc)
                        .filter_map(|e| imports::read_component(doc, e.id).ok())
                        .filter(|c| !c.missing && parts.contains_key(&c.output.body))
                        .map(|c| c.output.body)
                        .collect();
                    if components.is_empty() {
                        self.error = Some(text("No active KiCad components").into());
                    } else {
                        next = Some(components);
                    }
                }
                if let Some(ids) = checklist(ui, doc, self.selected, &parts, &mut selected) {
                    next = Some(ids);
                }
                if let Some(ids) = next {
                    if ids.len() > model::MAX_RENDER_PARTS {
                        self.error =
                            Some(text("A render selection can include up to 4096 parts.").into());
                    } else {
                        self.config.parts = ids;
                        self.error = None;
                        if self.draft.is_none()
                            && !self.config.parts.is_empty()
                            && self.part.is_some_and(|id| !self.config.parts.contains(&id))
                        {
                            self.part = None;
                            self.face = None;
                        }
                    }
                }
                if controls::inspector_action(ui, text("Fit selection"), !selected.is_empty())
                    .clicked()
                    && let Some(bounds) = selection_bounds(doc, scene, &selected)
                {
                    fit_camera(&mut self.config, bounds);
                }
            })
            .header_response
            .on_hover_text(text("Changes apply to every occurrence of this part."));
    }
}

fn checklist(
    ui: &mut egui::Ui,
    doc: &Document,
    scene_id: Option<EntityId>,
    parts: &BTreeMap<EntityId, bool>,
    selected: &mut BTreeSet<EntityId>,
) -> Option<Vec<EntityId>> {
    let mut next = None;
    let key = ui.make_persistent_id(("render-part-search", scene_id));
    let mut query = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_default();
    if ui
        .add(
            controls::inspector_text_edit(&mut query)
                .hint_text(text("Search parts"))
                .desired_width(controls::inspector_width(ui)),
        )
        .changed()
    {
        ui.data_mut(|d| d.insert_temp(key, query.clone()));
    }
    let query = query.trim().to_lowercase();
    let mut rows: Vec<_> = parts
        .keys()
        .filter_map(|id| doc.get(*id))
        .filter(|e| query.is_empty() || e.name.to_lowercase().contains(&query))
        .collect();
    rows.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    if rows.is_empty() {
        ui.small(text("No matching parts"));
    }
    egui::ScrollArea::vertical()
        .id_salt("render-checklist")
        .max_height(142.)
        .show_rows(ui, ui.spacing().interact_size.y, rows.len(), |ui, range| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            for part in &rows[range] {
                ui.push_id(part.id, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .button(text("Only"))
                            .on_hover_text(text("Show only this part"))
                            .clicked()
                        {
                            next = Some(vec![part.id]);
                        }
                        let mut show = selected.contains(&part.id);
                        // An empty saved list would silently revert to Model.
                        if ui
                            .add_enabled(
                                !show || selected.len() > 1,
                                egui::Checkbox::new(&mut show, &part.name),
                            )
                            .on_hover_text(&part.name)
                            .changed()
                        {
                            if show {
                                selected.insert(part.id);
                            } else {
                                selected.remove(&part.id);
                            }
                            next = Some(selected.iter().copied().collect());
                        }
                    });
                });
            }
        });
    next
}

fn selection_bounds(
    doc: &Document,
    scene: &Scene,
    parts: &BTreeSet<EntityId>,
) -> Option<[Point; 2]> {
    let roots: BTreeSet<_> = scene.instances().iter().map(|i| i.id).collect();
    let direct = scene
        .instances()
        .iter()
        .filter(|i| part_id(doc, i.id).is_some_and(|p| parts.contains(&p)))
        .filter_map(|i| {
            scene
                .native_instance_bounds(i.id)
                .or_else(|| scene.instance_bounds(i.id))
        });
    let leaves = scene
        .assembly_evaluation()
        .into_iter()
        .flat_map(|info| &info.leaves)
        .filter(|leaf| roots.contains(&leaf.path.root) && parts.contains(&leaf.component))
        .filter_map(|leaf| {
            scene
                .native_leaf_bounds(leaf)
                .or_else(|| scene.leaf_display_bounds(&leaf.path))
        });
    direct.chain(leaves).reduce(|[a, b], [c, d]| {
        [
            std::array::from_fn(|i| a[i].min(c[i])),
            std::array::from_fn(|i| b[i].max(d[i])),
        ]
    })
}

// Fit a bounding sphere inside the vertical camera frame, preserving the
// chosen view direction, projection and field of view.
fn fit_camera(config: &mut RenderScene, [a, b]: [Point; 2]) {
    let camera = &mut config.camera;
    let eye = sub(camera.eye_mm, camera.target_mm);
    let length = dot(eye, eye).sqrt();
    if length < 1e-3 {
        return;
    }
    let extent = sub(b, a);
    let radius = dot(extent, extent).sqrt().max(0.01) * 0.55;
    let distance = match &mut camera.projection {
        Projection::Perspective { fov_deg } => radius / (0.5 * fov_deg.to_radians()).portable_sin(),
        Projection::Orthographic { height_mm } => {
            *height_mm = (radius * 2.).min(1e9);
            radius * 2.
        }
    };
    camera.target_mm = std::array::from_fn(|i| a[i].midpoint(b[i]));
    camera.eye_mm = add(camera.target_mm, mul(eye, distance / length));
    if let Some(focus) = &mut config.studio.focus {
        focus.distance_mm = distance.clamp(0.001, 1e9);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{application::ui_harness::Harness, mechanical_import::tests::fixture};
    use multicad_core::document::{Entity, Mutation, Placement};
    use multicad_model::imports::{KicadOptions, read_kicad_file};

    #[test]
    fn render_checklist_isolates_kicad_components_and_restores_model_visibility() {
        let import = read_kicad_file(
            &fixture("control-panel.kicad_pcb"),
            &KicadOptions {
                components: Some(vec!["SW1".into(), "SW2".into()]),
                ..Default::default()
            },
        )
        .unwrap();
        let mut session = Session::new(Document::new("Control panel").unwrap()).unwrap();
        let board =
            imports::prepare_kicad_import(&session, 0, Actor::local(Channel::Ui), &import).unwrap();
        let switches: BTreeSet<_> = board
            .components
            .iter()
            .map(|(_, body, _)| body.body)
            .collect();
        let sw1 = board
            .components
            .iter()
            .find(|(name, _, _)| name == "SW1")
            .unwrap()
            .1
            .body;
        session.commit(board.model.prepared).unwrap();
        let mut hierarchy = session.document().hierarchy().clone();
        hierarchy.hidden.insert(sw1);
        let doc = session
            .document()
            .edited(&[Mutation::SetHierarchy(hierarchy)])
            .unwrap();
        let mut h = Harness::with_size(doc.clone(), egui::vec2(1360., 1120.));
        h.ctx.all_styles_mut(|style| style.animation_time = 0.);
        h.click_label("Render");
        h.until("first render", |app| app.render_ready());
        h.click_label("Place on sheet");
        h.click_label("Parts shown · Model");
        h.click_label("KiCad components only");
        h.until("component preview", |app| app.render_ready());
        let project = h.app.current();
        assert_eq!(
            project
                .studio
                .config
                .parts
                .iter()
                .copied()
                .collect::<BTreeSet<_>>(),
            switches
        );
        let mut studio = Studio {
            config: project.studio.config.clone(),
            ..Default::default()
        };
        let scene = studio.scene(project).unwrap().unwrap();
        let scoped = studio.scope(&doc, &scene).unwrap();
        assert!(
            scoped.parts.contains(&sw1),
            "explicit render can include a hidden part"
        );
        assert!(!scoped.parts.contains(&board.board.body));
        h.click_nth_checkbox("control-panel SW2", 0);
        h.click_nth_checkbox("control-panel SW1", 0);
        assert_eq!(
            h.app.current().studio.config.parts,
            [sw1],
            "the last part stays selected"
        );
        h.click_label("Fit selection");
        let [a, b] = scene.instance_bounds(sw1).unwrap();
        let target = h.app.current().studio.config.camera.target_mm;
        assert!((0..3).all(|i| (a[i].midpoint(b[i]) - target[i]).abs() < 0.001));
        h.click_label("Show all");
        assert_eq!(h.app.current().studio.config.parts.len(), 3);
        h.click_label("Search parts");
        h.frame(vec![egui::Event::Text("sw2".into())]);
        h.click_label("Only");
        let [solo] = h.app.current().studio.config.parts.as_slice() else {
            panic!("Only must isolate the matching switch")
        };
        assert_eq!(doc.get(*solo).unwrap().name, "control-panel SW2");
        h.click_label("Follow Model");
        assert!(h.app.current().studio.config.parts.is_empty());
        assert_eq!(h.app.current().session.document(), &doc);
    }

    #[test]
    fn one_render_row_reaches_both_instances_and_fit_preserves_projection() {
        let mut session = Session::new(Document::new("Repeat").unwrap()).unwrap();
        let part = model::PrimitiveRequest::new(
            "Pad",
            model::PrimitiveParameters::Box {
                size: [10., 20., 30.].map(model::length),
                frame: Default::default(),
            },
        );
        let edit = model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &part).unwrap();
        session.commit(edit.prepared).unwrap();
        let mut doc = session.document().clone();
        let copies = [-100., 100.].map(|x| {
            let item = Entity::new(
                "Pad copy",
                EntityData::Instance {
                    component: part.body,
                    placement: Placement {
                        translation_mm: [x, 0., 0.],
                        ..Default::default()
                    },
                    placement_source: None,
                },
            );
            let id = item.id;
            doc.insert(item).unwrap();
            id
        });
        let h = Harness::new(doc.clone());
        let mut studio = Studio::default();
        studio.config.parts = vec![part.body];
        let scene = studio.scene(h.app.current()).unwrap().unwrap();
        assert_eq!(
            available_parts(&doc, &scene, true),
            BTreeMap::from([(part.body, true)])
        );
        let scoped = studio.scope(&doc, &scene).unwrap();
        assert!(copies.iter().all(|id| scoped.parts.contains(id)));
        let bounds = selection_bounds(&doc, &scene, &BTreeSet::from([part.body])).unwrap();
        assert!(bounds[0][0] < -99. && bounds[1][0] > 109.);
        studio.config.camera.projection = Projection::Orthographic { height_mm: 1000. };
        fit_camera(&mut studio.config, bounds);
        assert!(
            matches!(studio.config.camera.projection, Projection::Orthographic {height_mm} if (210.0..260.0).contains(&height_mm))
        );
        assert!((studio.config.camera.target_mm[0] - 5.).abs() < 0.001);
    }
}

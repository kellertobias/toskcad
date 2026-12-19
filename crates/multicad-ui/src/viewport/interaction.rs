use super::{
    Hit, PickFilter, PickOptions, Scene, SceneStamp, SectionPlane, SectionView, Selection,
    gpu::{View, paint_scene_view},
};
use crate::{camera::Camera, navigation::DisplayStyle};
use eframe::egui::{self, Color32, Pos2, Rect, Stroke};
use multicad_core::{
    document::{Document, EntityData, EntityId},
    references::TopologyKind,
};
use std::{collections::BTreeSet, sync::Arc};
#[derive(Clone, Default)]
pub struct Interaction {
    pub(crate) references: Arc<[super::ReferencePlane]>,
    selected: Option<Hit>,
    /// Command (macOS) / Control-click face set (CAD-152). Empty for a plain
    /// single selection; otherwise every face in click order, and `selected`
    /// is the last one so single-hit consumers keep a primary face.
    faces: Vec<Hit>,
    hovered: Option<Hit>,
    parts: Arc<BTreeSet<EntityId>>,
    member_faces: Arc<Vec<(EntityId, u32)>>,
    /// Wall-hosted openings selected through the tree (CAD-428). They are
    /// source identities inside a wall, not Parts: their reveal faces join
    /// `member_faces` and their display-only elements are emphasized.
    openings: Arc<BTreeSet<EntityId>>,
    range_anchor: Option<EntityId>,
    pub filter: PickFilter,
    pub(crate) origin_axes: bool,
    pub section: SectionView,
    section_override: Option<Option<SectionPlane>>,
    reference_highlight: Option<Selection>,
    last_stamp: Option<SceneStamp>,
    last_pick_scene: std::sync::Weak<Scene>,
    display_scene: Option<Arc<Scene>>,
    last_query: Option<(
        Pos2,
        Rect,
        Camera,
        DisplayStyle,
        PickFilter,
        Option<SectionPlane>,
    )>,
}
impl Interaction {
    /// Paint an editable panel with its material finish while keeping the editor selection.
    pub(crate) fn for_panel_preview(&self, part: EntityId) -> Self {
        let mut preview = self.clone();
        preview.selected = preview.selected.filter(|hit| hit.instance != part);
        preview.faces.retain(|hit| hit.instance != part);
        Arc::make_mut(&mut preview.parts).remove(&part);
        Arc::make_mut(&mut preview.member_faces).retain(|(owner, _)| *owner != part);
        preview
    }

    /// A derived paint surface keeps the original native scene for hit/reference
    /// queries. A stale or foreign surface is never used by show().
    pub fn set_display_scene(&mut self, scene: Option<Arc<Scene>>) {
        self.display_scene = scene;
    }
    /// Explicit host clipping, including an unsectioned predecessor inspection.
    /// Other hosts retain their ordinary SectionView until they opt in.
    pub fn set_section_override(&mut self, section: Option<SectionPlane>) {
        self.section_override = Some(section);
    }
    fn effective_section(&self, derived: bool) -> Option<SectionPlane> {
        if derived {
            None
        } else {
            self.section_override
                .unwrap_or_else(|| self.section.plane())
        }
    }
    pub fn highlight_reference(&mut self, selection: Option<Selection>) {
        self.reference_highlight = selection;
    }
    #[cfg(test)]
    pub(crate) fn reference_highlight(&self) -> Option<&Selection> {
        self.reference_highlight.as_ref()
    }
    pub fn clear(&mut self) {
        self.selected = None;
        self.faces.clear();
        self.hovered = None;
        Arc::make_mut(&mut self.parts).clear();
        self.member_faces = Arc::default();
        self.openings = Arc::default();
        self.range_anchor = None;
        self.last_query = None;
    }
    /// Wall-hosted openings selected from the tree, if any.
    pub fn selected_openings(&self) -> &BTreeSet<EntityId> {
        &self.openings
    }
    /// The reveal faces highlighted for the selected sources, by instance.
    pub fn selected_member_faces(&self) -> &[(EntityId, u32)] {
        &self.member_faces
    }
    pub fn has_topology_selection(&self) -> bool {
        self.selected.is_some()
    }
    pub fn selected_hit(&self) -> Option<&Hit> {
        self.selected.as_ref()
    }
    /// Every selected face: the Command/Control-click set, or the single
    /// selected face. Edges, vertices and part sets are not included.
    pub fn selected_faces(&self) -> Vec<Hit> {
        if !self.faces.is_empty() {
            return self.faces.clone();
        }
        self.selected
            .iter()
            .filter(|hit| hit.key.kind == TopologyKind::Face)
            .cloned()
            .collect()
    }
    /// Command/Control-click on a face adds it to the face set, or removes it
    /// when it is already selected. A current single face selection seeds
    /// the set; part sets are replaced.
    fn toggle_face(&mut self, hit: Hit) {
        if self.faces.is_empty()
            && let Some(current) = self
                .selected
                .take()
                .filter(|h| h.key.kind == TopologyKind::Face)
        {
            self.faces.push(current);
        }
        if let Some(index) = self
            .faces
            .iter()
            .position(|f| f.instance == hit.instance && f.key == hit.key)
        {
            self.faces.remove(index);
        } else {
            self.faces.push(hit);
        }
        self.selected = self.faces.last().cloned();
        Arc::make_mut(&mut self.parts).clear();
        self.openings = Arc::default();
        self.range_anchor = None;
    }
    pub(crate) fn hovered_point(&self) -> Option<[f64; 3]> {
        self.hovered.as_ref().map(|hit| hit.point_mm)
    }
    pub fn hovered_instance(&self) -> Option<EntityId> {
        self.hovered.as_ref().map(|hit| hit.instance)
    }
    pub fn selected_id(&self) -> Option<EntityId> {
        self.parts
            .first()
            .copied()
            .or_else(|| self.selected.as_ref().map(|h| h.instance))
    }
    pub fn selected_ids(&self) -> BTreeSet<EntityId> {
        let mut ids = (*self.parts).clone();
        if let Some(hit) = &self.selected {
            ids.insert(hit.instance);
        }
        ids.extend(self.faces.iter().map(|hit| hit.instance));
        ids
    }
    /// Synchronize canonical tree selection with visible placed occurrences.
    /// The host retains non-rendered source/container selection separately.
    pub fn select_source_entities(
        &mut self,
        document: &Document,
        revision: u64,
        scene: &Scene,
        source: &BTreeSet<EntityId>,
    ) -> Result<(), String> {
        if scene.stamp().document != document.id() || scene.stamp().revision != revision {
            return Err("Wait for a current scene before selecting model occurrences".into());
        }
        // A door, window or cutout is a source identity in its wall.
        let openings: BTreeSet<EntityId> = source
            .iter()
            .copied()
            .filter(|id| {
                *id != document.id()
                    && document.get(*id).is_none()
                    && multicad_core::model::opening_host(document, *id).is_some()
            })
            .collect();
        if source
            .iter()
            .any(|id| *id != document.id() && document.get(*id).is_none() && !openings.contains(id))
        {
            return Err("The selected model entry no longer exists".into());
        }
        let selected = scene.instances().iter().filter(|instance| {
            source.contains(&instance.id) || document.get(instance.id).is_some_and(|entity| {
                matches!(entity.data, EntityData::Instance { component, .. } if source.contains(&component))
            })
        }).map(|instance| instance.id).collect();
        self.clear();
        let mut faces = scene.member_faces(source, &selected);
        faces.extend(scene.opening_faces(&openings));
        self.member_faces = Arc::new(faces);
        self.openings = Arc::new(openings);
        self.parts = Arc::new(selected);
        self.last_stamp = Some(scene.stamp());
        Ok(())
    }
    pub fn selected_bounds(&self, scene: &Scene) -> Option<[[f64; 3]; 2]> {
        let mut result: Option<[[f64; 3]; 2]> = None;
        for id in self.selected_ids() {
            if let Some(bounds) = scene.instance_bounds(id) {
                if let Some(current) = result.as_mut() {
                    for i in 0..3 {
                        current[0][i] = current[0][i].min(bounds[0][i]);
                        current[1][i] = current[1][i].max(bounds[1][i]);
                    }
                } else {
                    result = Some(bounds);
                }
            }
        }
        result
    }
    fn select_part(&mut self, id: EntityId, toggle: bool) {
        let old = self.selected.take().map(|hit| hit.instance);
        let faces: Vec<_> = self.faces.drain(..).map(|hit| hit.instance).collect();
        let parts = Arc::make_mut(&mut self.parts);
        if !toggle {
            parts.clear();
        } else {
            parts.extend(old);
            parts.extend(faces);
        }
        if !toggle || !parts.remove(&id) {
            parts.insert(id);
        }
        self.openings = Arc::default();
        self.range_anchor = Some(id);
        self.hovered = None;
        self.last_query = None;
    }
    pub fn tree(&mut self, ui: &mut egui::Ui, document: &Document, scene: &Scene) -> bool {
        let mut rows: Vec<_> = scene
            .instances()
            .iter()
            .filter_map(|i| document.get(i.id))
            .collect();
        rows.sort_by(|a, b| a.name.cmp(&b.name));
        if rows.is_empty() {
            return false;
        }
        ui.strong(crate::localization::text("Parts & instances"));
        let mut changed = false;
        egui::ScrollArea::vertical()
            .id_salt("solid-tree")
            .max_height(340.)
            .show_rows(ui, 22., rows.len(), |ui, range| {
                for i in range {
                    let e = rows[i];
                    let response = ui.selectable_label(self.parts.contains(&e.id)||self.selected.as_ref().is_some_and(|h|h.instance==e.id), &e.name)
                        .on_hover_text(crate::localization::text("Select this part · Cmd/Ctrl-click toggles · Shift-click selects a range"));
                    if response.clicked() {
                        self.member_faces = Arc::default();
                        let modifiers=crate::selection_input::click_modifiers(ui, &response);
                        if modifiers.shift && let Some(start)=self.range_anchor.and_then(|id|rows.iter().position(|row|row.id==id)) {
                            self.selected=None;
                            self.faces.clear();
                            let parts=Arc::make_mut(&mut self.parts);
                            if !modifiers.command {parts.clear();}
                            parts.extend(rows[start.min(i)..=start.max(i)].iter().map(|row|row.id));
                            self.hovered=None;
                            self.last_query=None;
                        } else {self.select_part(e.id,modifiers.command);}
                        changed = true;
                    }
                }
            });
        changed
    }
    pub fn inspector(
        &self,
        ui: &mut egui::Ui,
        document: &Document,
        summarized_tree_selection: Option<&BTreeSet<EntityId>>,
    ) {
        crate::controls::inspector_layout(ui);
        if self.parts.len() > 1 {
            if summarized_tree_selection.is_some() {
                return;
            }
            ui.strong(crate::localization::localized_format!(
                "{} selected parts",
                "{} ausgewählte Bauteile",
                self.parts.len()
            ));
            for id in self.parts.iter().take(12) {
                if let Some(entity) = document.get(*id) {
                    ui.label(&entity.name);
                }
            }
            if self.parts.len() > 12 {
                ui.small(crate::localization::localized_format!(
                    "… and {} more",
                    "… und {} weitere",
                    self.parts.len() - 12
                ));
            }
            let components: Vec<_> = self
                .parts
                .iter()
                .filter_map(|id| document.get(*id))
                .map(|entity| match entity.data {
                    EntityData::Instance { component, .. } => {
                        document.get(component).unwrap_or(entity)
                    }
                    _ => entity,
                })
                .collect();
            let materials: BTreeSet<_> = components
                .iter()
                .map(|entity| match entity.data {
                    EntityData::Part { material, .. } => material,
                    _ => None,
                })
                .collect();
            if materials.len() > 1 {
                ui.label(crate::localization::text("Material: Mixed"));
            } else if let Some(material) = materials
                .first()
                .copied()
                .flatten()
                .and_then(|id| document.get(id))
            {
                ui.label(crate::localization::localized_format!(
                    "Material: {}",
                    "Material: {}",
                    material.name
                ));
            }
            let shared_tags = components
                .iter()
                .map(|entity| match &entity.data {
                    EntityData::Part { tags, .. } => tags.clone(),
                    _ => BTreeSet::new(),
                })
                .reduce(|a, b| a.intersection(&b).cloned().collect())
                .unwrap_or_default();
            if !shared_tags.is_empty() {
                ui.label(crate::localization::localized_format!(
                    "Shared tags: {}",
                    "Gemeinsame Tags: {}",
                    shared_tags.into_iter().collect::<Vec<_>>().join(", ")
                ));
            }
            return;
        }
        let Some(id) = self.selected_id() else { return };
        let Some(entity) = document.get(id) else {
            return;
        };
        if summarized_tree_selection.is_none_or(|selection| selection.first() != Some(&id)) {
            ui.strong(&entity.name);
        }
        if self.faces.len() > 1 {
            ui.label(crate::localization::localized_format!(
                "{} faces selected",
                "{} Flächen ausgewählt",
                self.faces.len()
            ));
            ui.small(crate::localization::text(
                "Command/Control-click adds or removes a face · Escape clears",
            ));
        } else if let Some(hit) = &self.selected {
            ui.label(format!("{:?}", hit.key.kind));
            if hit.intent.is_none() {
                ui.small(crate::localization::text(
                    "No unique source reference is available for this selection.",
                ));
            }
            ui.small(crate::localization::localized_format!(
                "X {:.3} · Y {:.3} · Z {:.3} mm",
                "X {:.3} · Y {:.3} · Z {:.3} mm",
                hit.point_mm[0],
                hit.point_mm[1],
                hit.point_mm[2]
            ));
        }
        let component = match entity.data {
            EntityData::Instance { component, .. } => document.get(component).unwrap_or(entity),
            _ => entity,
        };
        if summarized_tree_selection.is_none()
            && let EntityData::Part { material, tags, .. } = &component.data
        {
            if let Some(material) = material.and_then(|id| document.get(id)) {
                ui.label(crate::localization::localized_format!(
                    "Material: {}",
                    "Material: {}",
                    material.name
                ));
            }
            if !tags.is_empty() {
                ui.label(crate::localization::localized_format!(
                    "Tags: {}",
                    "Tags: {}",
                    tags.iter().cloned().collect::<Vec<_>>().join(", ")
                ));
            }
        }
    }
    pub fn filter_control(&mut self, ui: &mut egui::Ui) {
        let label = crate::localization::localized_format!(
            "Selection · {}",
            "Auswahl · {}",
            self.filter.selection_label()
        );
        egui::ComboBox::from_id_salt("viewport-selection-filter")
            .width(0.)
            .selected_text(label)
            .show_ui(ui, |ui| {
                for filter in PickFilter::ALL {
                    ui.selectable_value(&mut self.filter, filter, filter.selection_label());
                }
            });
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        scene: Arc<Scene>,
        camera: Camera,
        style: DisplayStyle,
        enabled: bool,
    ) {
        self.show_in_pane(ui, response, scene, camera, style, enabled, 0);
    }
    /// Handle one interactive viewport and paint its assigned GPU pane.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn show_in_pane(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        scene: Arc<Scene>,
        camera: Camera,
        style: DisplayStyle,
        enabled: bool,
        pane_slot: usize,
    ) {
        let section = self.effective_section(self.derived_scene(&scene).is_some());
        // Section scope and side can change without a document revision.
        if !self.last_pick_scene.ptr_eq(&Arc::downgrade(&scene)) {
            self.last_pick_scene = Arc::downgrade(&scene);
            self.last_query = None;
            self.hovered = None;
        }
        if self.last_stamp != Some(scene.stamp()) {
            if self.last_stamp.is_some_and(|old| {
                old.document == scene.stamp().document && old.revision == scene.stamp().revision
            }) {
                self.selected = self
                    .selected
                    .as_ref()
                    .and_then(|hit| scene.refresh_hit(hit));
                if !self.faces.is_empty() {
                    // Display refinement of the same revision: keep faces that
                    // still resolve; the primary follows the remaining set.
                    self.faces = self
                        .faces
                        .iter()
                        .filter_map(|hit| scene.refresh_hit(hit))
                        .collect();
                    self.selected = self.faces.last().cloned();
                }
                Arc::make_mut(&mut self.parts)
                    .retain(|id| scene.instances().iter().any(|i| i.id == *id));
                self.hovered = None;
                self.last_query = None;
            } else {
                let same_document = self
                    .last_stamp
                    .is_some_and(|old| old.document == scene.stamp().document);
                let parts = if same_document {
                    self.parts.clone()
                } else {
                    Arc::default()
                };
                self.clear();
                self.parts = parts;
                Arc::make_mut(&mut self.parts)
                    .retain(|id| scene.instances().iter().any(|i| i.id == *id));
            }
            self.last_stamp = Some(scene.stamp());
        }
        if enabled
            && response.hovered()
            && let Some(pointer) = response.hover_pos()
        {
            let query = (pointer, response.rect, camera, style, self.filter, section);
            if self.last_query != Some(query) {
                self.hovered = scene.pick_screen_with(
                    camera,
                    response.rect,
                    pointer,
                    PickOptions {
                        filter: self.filter,
                        include_hidden: matches!(
                            style,
                            DisplayStyle::Wire | DisplayStyle::AllEdges
                        ),
                        section,
                    },
                );
                self.last_query = Some(query);
            }
            if response.clicked() {
                self.member_faces = Arc::default();
                let modifiers = crate::selection_input::click_modifiers(ui, response);
                if let Some(hit) = self.hovered.clone()
                    && modifiers.command
                    && !modifiers.shift
                    && self.filter != PickFilter::Parts
                    && hit.key.kind == TopologyKind::Face
                {
                    // CAD-152: Command (macOS) / Control toggles faces.
                    self.toggle_face(hit);
                } else if let Some(hit) = self.hovered.clone()
                    && (self.filter == PickFilter::Parts
                        || self.filter == PickFilter::Auto
                            && (modifiers.command || modifiers.shift))
                {
                    self.select_part(hit.instance, modifiers.command || modifiers.shift);
                    // The host captures the actual clicked occurrence even when
                    // a Parts/modifier click stores a set rather than a face.
                    self.hovered = Some(hit);
                } else {
                    self.selected = self.hovered.clone();
                    self.faces.clear();
                    Arc::make_mut(&mut self.parts).clear();
                    self.range_anchor = None;
                }
            }
        } else {
            self.hovered = None;
            self.last_query = None;
        }
        self.paint_pane(
            ui.painter(),
            response.rect,
            scene,
            camera,
            style,
            (pane_slot, true),
        );
    }

    /// Paint the shared selection in a read-only projection of the current scene.
    pub(crate) fn paint_in_pane(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        scene: Arc<Scene>,
        camera: Camera,
        style: DisplayStyle,
        pane_slot: usize,
    ) {
        self.paint_pane(painter, rect, scene, camera, style, (pane_slot, false));
    }

    fn derived_scene(&self, scene: &Scene) -> Option<&Arc<Scene>> {
        self.display_scene.as_ref().filter(|display| {
            display.stamp() == scene.stamp()
                && display.model_evaluation().map(|info| info.source_hash)
                    == scene.model_evaluation().map(|info| info.source_hash)
        })
    }

    fn render_selection(&self) -> Option<Selection> {
        if let Some(reference) = &self.reference_highlight {
            return Some(reference.clone());
        }
        let hit = self.hovered.as_ref().or(self.selected.as_ref());
        let selection = hit.map(|h| match h.key.kind {
            TopologyKind::Face => {
                if self.hovered.is_some() && self.filter == PickFilter::Parts {
                    Selection::Part(h.instance)
                } else {
                    Selection::Face {
                        instance: h.instance,
                        ordinal: h.key.ordinal,
                    }
                }
            }
            TopologyKind::Edge => Selection::Edge {
                instance: h.instance,
                ordinal: h.key.ordinal,
            },
            TopologyKind::Vertex => Selection::Vertex {
                instance: h.instance,
                ordinal: h.key.ordinal,
            },
        });
        if self.hovered.is_some()
            && self.filter != PickFilter::Auto
            && (self.filter != PickFilter::Faces || self.faces.is_empty())
        {
            selection
        } else if !self.member_faces.is_empty() || !self.openings.is_empty() {
            // Display elements of selected openings are drawn emphasized
            // like whole parts; their identities never join `parts`.
            let parts = if self.openings.is_empty() {
                self.parts.clone()
            } else {
                Arc::new(self.parts.union(&self.openings).copied().collect())
            };
            Some(Selection::PartsAndFaces {
                parts,
                faces: self.member_faces.clone(),
            })
        } else if !self.faces.is_empty() {
            let mut faces: Vec<_> = self
                .faces
                .iter()
                .map(|hit| (hit.instance, hit.key.ordinal))
                .collect();
            if let Some(hover) = self
                .hovered
                .as_ref()
                .filter(|h| h.key.kind == TopologyKind::Face && self.filter != PickFilter::Parts)
                && !faces.contains(&(hover.instance, hover.key.ordinal))
            {
                faces.push((hover.instance, hover.key.ordinal));
            }
            Some(Selection::Faces(Arc::new(faces)))
        } else if self.parts.is_empty() {
            selection
        } else {
            Some(Selection::Parts(self.parts.clone()))
        }
    }

    fn paint_pane(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        scene: Arc<Scene>,
        camera: Camera,
        style: DisplayStyle,
        (pane_slot, active): (usize, bool),
    ) {
        let derived = self.derived_scene(&scene);
        let section = self.effective_section(derived.is_some());
        let bounds = scene.world_bounds();
        let selection = self.render_selection();
        let vertex = |instance, ordinal| {
            let item = scene.instances().iter().find(|item| item.id == instance)?;
            let point = scene
                .producer_geometry(item.geometry)?
                .points()
                .iter()
                .find(|point| point.index == ordinal)?;
            Some(item.transform.point(point.position_mm))
        };
        let selected = self
            .selected
            .as_ref()
            .filter(|hit| hit.key.kind == TopologyKind::Vertex)
            .and_then(|hit| vertex(hit.instance, hit.key.ordinal));
        let highlight = match &selection {
            Some(Selection::Vertex { instance, ordinal }) => vertex(*instance, *ordinal),
            _ => None,
        };
        paint_scene_view(
            painter,
            rect,
            derived.cloned().unwrap_or(scene),
            View {
                camera,
                size: rect.size(),
                selection,
                style,
                section,
                references: self.references.clone(),
                origin_axes: self.origin_axes,
            },
            pane_slot,
            active,
        );
        if derived.is_none() {
            self.section.overlay(painter, camera, rect, bounds);
        }
        for point in selected
            .into_iter()
            .chain(highlight.filter(|p| Some(*p) != selected))
        {
            let [x, y, z] = camera.project(point.map(|v| v as f32), rect);
            let center = Pos2::new(x, y);
            if rect.contains(center)
                && (!camera.perspective || z > 0.1)
                && section.is_none_or(|s| s.contains(point))
            {
                painter.circle_stroke(
                    center,
                    4.,
                    Stroke::new(1.5, Color32::from_rgb(245, 184, 75)),
                );
            }
        }
    }
}

impl Scene {
    pub(crate) fn command_hit(
        &self,
        owner: EntityId,
        kind: TopologyKind,
        ordinal: u32,
    ) -> Result<Hit, String> {
        use multicad_core::references::TopologyKey;
        let instance = self
            .instances()
            .iter()
            .find(|i| i.id == owner)
            .ok_or("Choose a visible part or instance")?;
        let key = TopologyKey { kind, ordinal };
        let geometry = self
            .geometries()
            .get(&instance.geometry)
            .ok_or("Missing visible geometry")?;
        // Only the visual anchor uses tessellation. The source reference comes from
        // the native topology snapshot in make_hit, just as for a pointer pick.
        let point = match kind {
            TopologyKind::Face => geometry
                .triangle_faces()
                .iter()
                .position(|f| *f == ordinal)
                .and_then(|i| {
                    let tri = geometry.indices().get(i * 3..i * 3 + 3)?;
                    Some(std::array::from_fn(|axis| {
                        tri.iter()
                            .map(|&v| geometry.vertices()[v as usize][axis])
                            .sum::<f64>()
                            / 3.
                    }))
                }),
            TopologyKind::Edge => geometry
                .edges()
                .iter()
                .find(|e| e.index == ordinal)
                .and_then(|e| e.points_mm.get(e.points_mm.len() / 2).copied()),
            TopologyKind::Vertex => geometry
                .points()
                .iter()
                .find(|v| v.index == ordinal)
                .map(|v| v.position_mm),
        }
        .ok_or("No visible element for this ordinal. List the current topology.")?;
        self.make_hit(owner, key, instance.transform.point(point), 0.)
            .filter(|h| h.intent.is_some())
            .ok_or_else(|| "This element has no unambiguous native reference".into())
    }
}
impl Interaction {
    pub(crate) fn select_command_hits(&mut self, hits: Vec<Hit>) {
        let mut hits = hits.into_iter();
        let Some(hit) = hits.next() else { return };
        self.clear();
        self.filter = match hit.key.kind {
            TopologyKind::Face => PickFilter::Faces,
            TopologyKind::Edge => PickFilter::Edges,
            TopologyKind::Vertex => PickFilter::Vertices,
        };
        self.last_stamp = Some(hit.stamp);
        self.selected = Some(hit);
        for extra in hits {
            self.toggle_face(extra);
        }
    }
}

#[cfg(test)]
mod tests;

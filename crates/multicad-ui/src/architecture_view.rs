//! Local Architecture navigation over canonical levels and native geometry.
//! This metadata never creates a second building model or changes ownership.
mod elevation_outline;
use crate::{
    camera::Camera,
    egui,
    viewport::{PlanReferenceSide, Scene, paint_plan_references},
};
use multicad_core::{
    document::{Document, EntityData, EntityId},
    equipment,
    hierarchy::Index,
    model,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(crate) fn elevation_label(millimeters: f64) -> String {
    let unit = crate::preferences::length_unit();
    let shown = format!("{:.*}", unit.precision(), unit.from_mm(millimeters));
    let shown = shown.trim_end_matches('0').trim_end_matches('.');
    let shown = if shown == "-0" { "0" } else { shown };
    format!("{shown} {}", unit.symbol())
}

/// Saved user-local context, separate from CAD source and Undo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Recall {
    pub plan: bool,
    pub level: Option<EntityId>,
}

#[derive(Clone, Debug)]
pub struct Member {
    pub id: EntityId,
    pub name: String,
    pub kind: &'static str,
}

#[derive(Clone, Debug)]
pub struct Level {
    pub id: Option<EntityId>,
    pub name: String,
    pub elevation_mm: Result<f64, String>,
    slab_thickness_mm: Option<f64>,
    height_mm: Option<f64>,
    wall_top_mm: Option<f64>,
    pub owner: Result<String, String>,
    pub members: Vec<Member>,
}

/// Source facts cached once per document revision, including repair diagnostics.
pub struct Levels {
    pub stamp: (EntityId, u64),
    pub rows: Vec<Level>,
    ground_mm: Option<f64>,
    pub diagnostics: Vec<String>,
    membership: BTreeMap<EntityId, Option<EntityId>>,
}
impl Levels {
    pub fn new(document: &Document, revision: u64) -> Self {
        let parameters = multicad_core::parameters::evaluate(document).map_err(|e| e.to_string());
        let index = Index::new(document).map_err(|e| e.to_string());
        let owner = |id| {
            index.as_ref().map_err(Clone::clone).and_then(|index| {
                index
                    .parent(id)
                    .map(|parent| crate::model_tree::container_path(document, index, parent))
                    .map_err(|e| e.to_string())
            })
        };
        let mut rows: Vec<_> = model::levels(document)
            .map(|entity| {
                let resolved = parameters
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|parameters| {
                        model::resolve_level(document, parameters, entity.id)
                            .map_err(|e| e.to_string())
                    });
                Level {
                    id: Some(entity.id),
                    name: entity.name.clone(),
                    slab_thickness_mm: resolved.as_ref().ok().map(|level| level.slab_mm),
                    height_mm: resolved.as_ref().ok().map(|level| level.height_mm),
                    wall_top_mm: None,
                    elevation_mm: resolved.map(|level| level.elevation_mm),
                    owner: owner(entity.id),
                    members: vec![],
                }
            })
            .collect();
        rows.sort_by(|a, b| {
            a.elevation_mm
                .as_ref()
                .ok()
                .copied()
                .unwrap_or(f64::INFINITY)
                .total_cmp(
                    &b.elevation_mm
                        .as_ref()
                        .ok()
                        .copied()
                        .unwrap_or(f64::INFINITY),
                )
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        rows.push(Level {
            id: None,
            name: "World / unassigned".into(),
            elevation_mm: Ok(0.),
            slab_thickness_mm: None,
            height_mm: None,
            wall_top_mm: None,
            owner: Ok(document.name().into()),
            members: vec![],
        });
        let mut result = Self {
            stamp: (document.id(), revision),
            rows,
            ground_mm: None,
            diagnostics: vec![],
            membership: BTreeMap::new(),
        };
        match model::ground(document) {
            Ok(Some((_, ground))) => result.ground_mm = Some(ground.elevation_mm),
            Ok(None) => {}
            Err(error) => result.diagnostics.push(error.to_string()),
        }
        let mut slab_depths = BTreeMap::new();
        for entity in document.entities() {
            let source = match &entity.data {
                EntityData::Feature { definition, .. }
                | EntityData::Extension { definition, .. } => definition.type_id.as_str(),
                _ => continue,
            };
            if source == model::FENCE_MEMBER_TYPE {
                match model::read_fence_member(document, entity.id).and_then(|member| {
                    model::read_fence_run(document, member.run)
                        .map(|run| (member.output.body, run.level))
                }) {
                    Ok((body, level)) => {
                        result.membership.insert(entity.id, level);
                        result.membership.insert(body, level);
                    }
                    Err(error) => result.diagnostics.push(format!("{}: {error}", entity.name)),
                }
                continue;
            }
            let membership = match source {
                model::WALL_TYPE => model::read_wall(document, entity.id)
                    .map(|wall| (wall.output.body, wall.level, "Wall")),
                model::SLAB_TYPE => model::read_slab(document, entity.id).map(|slab| {
                    (
                        slab.output.body,
                        Some(slab.level),
                        match slab.kind {
                            model::SlabKind::Slab => "Floor slab",
                            model::SlabKind::Pedestal => "Pedestal",
                        },
                    )
                }),
                model::CURTAIN_TYPE => model::read_curtain_wall(document, entity.id)
                    .map(|w| (w.output.body, w.level, "Curtain wall")),
                model::PAVING_TYPE => model::read_paving(document, entity.id).map(|r| {
                    let level = match &r.grade {
                        model::PathGrade::Ramp { ends } => ends.iter().find_map(|e| {
                            if let model::RampDatum::Level { id } = e {
                                Some(*id)
                            } else {
                                None
                            }
                        }),
                        _ => None,
                    };
                    (r.output.body, level, r.kind.label())
                }),
                model::CEILING_TYPE => model::read_ceiling(document, entity.id)
                    .map(|r| (r.output.body, Some(r.level), "Ceiling")),
                model::ROOF_TYPE => model::read_roof(document, entity.id)
                    .map(|r| (r.output.body, Some(r.level), "Roof")),
                model::STRUCTURAL_TYPE => model::read_structural(document, entity.id)
                    .map(|s| (s.output.body, s.level, s.kind.label())),
                model::STAIR_TYPE => model::read_stair(document, entity.id)
                    .map(|stair| (stair.output.body, Some(stair.level), "Stair")),
                equipment::ATTACHMENT_TYPE => equipment::read_attachment(document, entity.id)
                    .map(|attachment| (attachment.owner, Some(attachment.floor), "Equipment")),
                model::FENCE_RUN_KIND => model::read_fence_run(document, entity.id)
                    .map(|run| (run.group, run.level, "Fence")),
                multicad_core::plants::INSTANCE_TYPE => {
                    let EntityData::Extension { definition, .. } = &entity.data else {
                        unreachable!()
                    };
                    multicad_core::plants::PlantInstance::from_definition(definition)
                        .and_then(|plant| {
                            multicad_core::symbols::read_instance(document, plant.symbol_instance)
                        })
                        .map(|symbol| (symbol.instance, None, "Plant"))
                }
                _ => continue,
            };
            let membership = match membership {
                Ok(value) => Some(value),
                Err(error) => {
                    result.diagnostics.push(format!("{}: {error}", entity.name));
                    None
                }
            };
            if let Some((body, level, kind)) = membership {
                result.membership.insert(entity.id, level);
                result.membership.insert(body, level);
                if !result.rows.iter().any(|row| row.id == level) {
                    let message = format!("Missing level {}", level.expect("world row exists"));
                    result.diagnostics.push(message.clone());
                    result.rows.push(Level {
                        id: level,
                        name: message.clone(),
                        elevation_mm: Err(message),
                        slab_thickness_mm: None,
                        height_mm: None,
                        wall_top_mm: None,
                        owner: Err("Restore the level or repair its dependent objects".into()),
                        members: vec![],
                    });
                }
                let row = result
                    .rows
                    .iter_mut()
                    .find(|row| row.id == level)
                    .expect("level row");
                let name = document
                    .get(body)
                    .map_or_else(|| entity.name.clone(), |body| body.name.clone());
                if source == model::WALL_TYPE
                    && row.id.is_some()
                    && let Ok(parameters) = &parameters
                    && let Ok(wall) = model::read_wall(document, entity.id)
                    && let Ok(wall) = model::resolve_wall(document, parameters, &wall)
                {
                    let top = wall.base_z_mm + wall.height_mm;
                    row.wall_top_mm =
                        Some(row.wall_top_mm.map_or(top, |previous| previous.max(top)));
                }
                if source == model::SLAB_TYPE
                    && kind == "Floor slab"
                    && let Ok(parameters) = &parameters
                    && let Ok(slab) = model::read_slab(document, entity.id)
                    && let Ok(slab) = model::resolve_slab(document, parameters, &slab)
                {
                    // Show the deepest actual floor section when several rooms
                    // share a level. Ignore above-floor pedestals.
                    let depth = slab_depths.entry(level).or_insert(0.0_f64);
                    *depth = depth.max(slab.top_mm - slab.bottom_mm);
                    row.slab_thickness_mm = Some(*depth);
                }
                row.members.push(Member {
                    id: body,
                    name,
                    kind,
                });
            }
        }
        for row in &mut result.rows {
            row.members
                .sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        }
        result
    }
    pub(super) fn sidebar_rows(&self) -> Vec<&Level> {
        let mut rows: Vec<_> = self.rows.iter().collect();
        let named_elevation = |level: &Level| {
            level
                .id
                .and(level.elevation_mm.as_ref().ok().copied())
                .unwrap_or(f64::NEG_INFINITY)
        };
        rows.sort_by(|a, b| {
            named_elevation(b)
                .total_cmp(&named_elevation(a))
                .then_with(|| a.id.is_none().cmp(&b.id.is_none()))
        });
        rows
    }

    pub fn level_for(&self, entity: EntityId) -> Option<Option<EntityId>> {
        self.membership.get(&entity).copied()
    }
    fn first_named(&self) -> Option<EntityId> {
        self.rows
            .iter()
            .find(|level| level.id.is_some() && level.elevation_mm.is_ok())
            .and_then(|level| level.id)
    }
    fn only_world(&self) -> bool {
        self.rows.iter().all(|level| level.id.is_none())
    }
    pub fn elevation(&self, level: Option<EntityId>) -> Result<f64, String> {
        self.rows
            .iter()
            .find(|row| row.id == level)
            .ok_or_else(|| "The active level is missing; choose or repair a level".to_owned())?
            .elevation_mm
            .clone()
    }
    /// Keep each level on the world Z axis, independent of model extents.
    pub(crate) fn paint_guides(
        &self,
        painter: &egui::Painter,
        camera: Camera,
        rect: egui::Rect,
        active: Option<EntityId>,
    ) {
        let area = rect.shrink(6.);
        if area.width() < 60. || area.height() < 26. {
            return;
        }
        let painter = painter.with_clip_rect(rect);
        let mut used = Vec::<egui::Rect>::new();
        // Reserve space for the active level first, including in top view
        // where several elevations can project onto the same point.
        let rows = self.rows.iter().filter(|row| row.id.is_some());
        let mut markers = Vec::<egui::Pos2>::new();
        for row in rows
            .clone()
            .filter(|row| row.id == active)
            .chain(rows.filter(|row| row.id != active))
        {
            let Ok(z) = row.elevation_mm else { continue };
            let [x, y, depth] = camera.project([0., 0., z as f32], rect);
            let anchor = egui::pos2(x, y);
            if !rect.contains(anchor)
                || !depth.is_finite()
                || (camera.perspective && depth < crate::camera::PERSPECTIVE_NEAR_MM)
            {
                continue;
            }
            if markers.iter().any(|point| point.distance(anchor) < 5.) {
                continue;
            }
            markers.push(anchor);
            let color = elevation_outline::level_color(row.id == active);
            let mut job = egui::text::LayoutJob::simple_singleline(
                row.name.clone(),
                egui::FontId::proportional(10.),
                color,
            );
            job.wrap.max_width = (area.width() - 10.).min(124.);
            job.wrap.max_rows = 1;
            let name = painter.layout_job(job);
            let value =
                painter.layout_no_wrap(elevation_label(z), egui::FontId::proportional(9.), color);
            let size = egui::vec2(
                name.size().x.max(value.size().x) + 10.,
                name.size().y + value.size().y + 4.,
            );
            // Prefer the outside of the model. Never move the anchor to
            // accommodate the text or draw a line through the building.
            let side = if x < rect.center().x { -1. } else { 1. };
            let label = [0., -1., 1.].into_iter().find_map(|offset| {
                [side, -side].into_iter().find_map(|direction| {
                    let center = anchor
                        + egui::vec2(direction * (size.x * 0.5 + 9.), offset * (size.y + 3.));
                    let label = egui::Rect::from_center_size(center, size);
                    (area.contains_rect(label) && used.iter().all(|other| !other.intersects(label)))
                        .then_some(label)
                })
            });
            if let Some(label) = label {
                painter.line_segment([anchor, label.clamp(anchor)], egui::Stroke::new(1., color));
                painter.rect_filled(label, 3., crate::theme::PANEL);
                let top = label.min + egui::vec2(5., 2.);
                painter.galley(top + egui::vec2(0., name.size().y), value, color);
                painter.galley(top, name, color);
                used.push(label);
            }
            painter.circle_filled(anchor, 2.5, color);
        }
    }
    /// Preserve source visibility while omitting other levels from both paint
    /// and picking. Reference instances/topology remain in the native receipt.
    pub fn plan_scene(
        &self,
        scene: &Arc<Scene>,
        level: Option<EntityId>,
        include_world: bool,
    ) -> Result<Arc<Scene>, String> {
        if self.stamp != (scene.stamp().document, scene.stamp().revision) {
            return Err("Wait for a current native model before viewing this level".into());
        }
        self.elevation(level)?;
        let visible: BTreeSet<_> = scene
            .instances()
            .iter()
            .filter(|instance| {
                self.level_for(instance.id)
                    .is_none_or(|owner| owner == level || include_world && owner.is_none())
            })
            .map(|instance| instance.id)
            .collect();
        if visible.len() == scene.instances().len() {
            Ok(scene.clone())
        } else {
            scene.visible_subset(&visible)
        }
    }
}

#[derive(Default)]
pub struct Context {
    pub enabled: bool,
    pub(crate) previous_section: Option<crate::viewport::SectionView>,
    pub recall: Recall,
    initialized: bool,
    pub levels: Option<Levels>,
    pub references_above: bool,
    pub references_below: bool,
    spatial_camera: Option<Camera>,
    plan_camera: Option<Camera>,
    filtered: Option<(Arc<Scene>, Option<EntityId>, Arc<Scene>)>,
    preview_filtered: Option<(Arc<Scene>, Option<EntityId>, Arc<Scene>)>,
    include_world: bool,
    rendered: Option<(Arc<Scene>, Arc<Scene>)>,
    plan_fit_pending: bool,
}
pub(crate) struct PlanReferences {
    scene: Arc<Scene>,
    sources: BTreeMap<EntityId, PlanReferenceSide>,
}

impl PlanReferences {
    pub(crate) fn paint(
        &self,
        active: &Scene,
        painter: &egui::Painter,
        camera: Camera,
        rect: egui::Rect,
    ) {
        if self.scene.stamp() == active.stamp()
            && self.scene.model_evaluation().map(|info| info.source_hash)
                == active.model_evaluation().map(|info| info.source_hash)
        {
            paint_plan_references(painter, &self.scene, camera, rect, &self.sources);
        }
    }
}

impl Context {
    pub fn saved(&self) -> Option<Recall> {
        self.initialized.then_some(self.recall)
    }
    pub fn sync(&mut self, document: &Document, revision: u64) {
        if self
            .levels
            .as_ref()
            .is_none_or(|levels| levels.stamp != (document.id(), revision))
        {
            let levels = Levels::new(document, revision);
            if !self.initialized {
                self.recall.level = levels.first_named();
                self.initialized = true;
            } else if let Some(previous) = &self.levels
                && previous.stamp.0 == document.id()
            {
                if levels.only_world() {
                    self.recall.level = None;
                } else if self.recall.level.is_none() && previous.only_world() {
                    self.recall.level = levels.first_named();
                }
            }
            self.levels = Some(levels);
            self.filtered = None;
        }
    }
    pub fn restore(&mut self, recall: Recall, camera: &mut Camera) {
        let enabled = self.enabled;
        self.set_enabled(false, camera);
        self.recall = recall;
        self.initialized = true;
        self.filtered = None;
        self.set_enabled(enabled, camera);
    }
    pub fn elevation(&self) -> Result<f64, String> {
        self.levels
            .as_ref()
            .ok_or("Architecture levels are not ready")?
            .elevation(self.recall.level)
    }
    pub fn planar(&self) -> bool {
        self.enabled && self.recall.plan
    }
    pub fn set_enabled(&mut self, enabled: bool, camera: &mut Camera) {
        if self.enabled == enabled {
            return;
        }
        if self.recall.plan {
            if enabled {
                self.enter_plan(camera);
            } else {
                self.leave_plan(camera);
            }
        }
        self.enabled = enabled;
    }
    pub fn set_plan(&mut self, plan: bool, camera: &mut Camera) {
        if self.recall.plan == plan {
            return;
        }
        self.recall.plan = plan;
        if self.enabled {
            if plan {
                self.enter_plan(camera);
            } else {
                self.leave_plan(camera);
            }
        }
    }
    fn enter_plan(&mut self, camera: &mut Camera) {
        self.plan_fit_pending |= self.plan_camera.is_none();
        self.spatial_camera = Some(*camera);
        if let Some(plan) = self.plan_camera {
            *camera = plan;
        }
        self.constrain(camera);
    }
    fn leave_plan(&mut self, camera: &mut Camera) {
        self.plan_camera = Some(*camera);
        if let Some(spatial) = self.spatial_camera.take() {
            *camera = spatial;
        }
    }
    pub fn constrain(&self, camera: &mut Camera) {
        camera.yaw = Camera::PLAN_YAW;
        camera.pitch = std::f32::consts::FRAC_PI_2;
        camera.perspective = false;
        if let Ok(elevation) = self.elevation() {
            camera.target[2] = elevation as f32;
        }
    }
    pub fn home_plan(&self, bounds: Option<[[f64; 3]; 2]>, rect: crate::egui::Rect) -> Camera {
        let mut camera = Camera {
            target: [0.; 3],
            scale: 0.05,
            ..Default::default()
        };
        self.constrain(&mut camera);
        if let Some([low, high]) = bounds
            && low.iter().chain(&high).all(|v| v.is_finite())
            && rect.is_finite()
            && rect.width() > 64.
            && rect.height() > 64.
        {
            for axis in 0..2 {
                camera.target[axis] = ((low[axis] + high[axis]) * 0.5) as f32;
            }
            let width = (high[0] - low[0]).max(1.) as f32;
            let height = (high[1] - low[1]).max(1.) as f32;
            camera.scale = ((rect.width() - 64.) / width)
                .min((rect.height() - 96.).max(32.) / height)
                .clamp(Camera::MIN_SCALE, Camera::MAX_SCALE);
        }
        camera
    }
    pub fn scene(&mut self, scene: &Arc<Scene>) -> Result<Arc<Scene>, String> {
        if !self.planar() {
            return Ok(scene.clone());
        }
        if let Some(Err(error)) = scene.architecture_plan() {
            return Err(format!("Native plan unavailable: {error}"));
        }
        if let Some((source, level, view)) = &self.filtered
            && Arc::ptr_eq(source, scene)
            && *level == self.recall.level
        {
            return Ok(view.clone());
        }
        let view = self
            .levels
            .as_ref()
            .ok_or("Architecture levels are not ready")?
            .plan_scene(scene, self.recall.level, self.include_world)?;
        self.filtered = Some((scene.clone(), self.recall.level, view.clone()));
        Ok(view)
    }
    pub(crate) fn plan_references(
        &self,
        scene: &Arc<Scene>,
        preview_levels: Option<&Levels>,
    ) -> Option<PlanReferences> {
        if !self.planar() || !(self.references_above || self.references_below) {
            return None;
        }
        let current = self.recall.level?;
        let levels = preview_levels.or(self.levels.as_ref())?;
        if levels.stamp != (scene.stamp().document, scene.stamp().revision) {
            return None;
        }
        let active = levels.elevation(Some(current)).ok()?;
        let directions: BTreeMap<_, _> = levels
            .rows
            .iter()
            .filter_map(|row| {
                let level = row.id?;
                let elevation = *row.elevation_mm.as_ref().ok()?;
                let side = if elevation > active && self.references_above {
                    PlanReferenceSide::Above
                } else if elevation < active && self.references_below {
                    PlanReferenceSide::Below
                } else {
                    return None;
                };
                Some((level, side))
            })
            .collect();
        let sources: BTreeMap<_, _> = scene
            .instances()
            .iter()
            .filter_map(|instance| {
                let owner = levels.level_for(instance.id).flatten()?;
                Some((instance.id, *directions.get(&owner)?))
            })
            .collect();
        (!sources.is_empty()).then(|| PlanReferences {
            scene: scene.clone(),
            sources,
        })
    }
    pub fn take_plan_fit(&mut self) -> bool {
        std::mem::take(&mut self.plan_fit_pending)
    }
    pub(crate) fn set_world_context(&mut self, include_world: bool) {
        if self.include_world != include_world {
            self.include_world = include_world;
            self.filtered = None;
            self.preview_filtered = None;
        }
    }
    pub(crate) fn preview_scene(
        &mut self,
        scene: &Arc<Scene>,
        levels: &Levels,
    ) -> Result<Arc<Scene>, String> {
        if !self.planar() {
            return Ok(scene.clone());
        }
        if let Some(Err(error)) = scene.architecture_plan() {
            return Err(format!("Native plan unavailable: {error}"));
        }
        let level = self.recall.level.or_else(|| {
            self.levels
                .as_ref()
                .filter(|levels| levels.only_world())
                .and_then(|_| levels.first_named())
        });
        if let Some((source, cached_level, view)) = &self.preview_filtered
            && Arc::ptr_eq(source, scene)
            && *cached_level == level
        {
            return Ok(view.clone());
        }
        let view = levels.plan_scene(scene, level, self.include_world)?;
        self.preview_filtered = Some((scene.clone(), level, view.clone()));
        Ok(view)
    }
    pub fn render_scene(&mut self, scene: &Arc<Scene>) -> Result<Arc<Scene>, String> {
        if !self.planar() {
            return Ok(scene.clone());
        }
        if let Some((source, view)) = &self.rendered
            && Arc::ptr_eq(source, scene)
        {
            return Ok(view.clone());
        }
        let view = match scene.architecture_plan() {
            Some(Ok(plan)) => plan.surface_scene(scene)?,
            Some(Err(error)) => return Err(format!("Native plan unavailable: {error}")),
            None => scene.clone(),
        };
        self.rendered = Some((scene.clone(), view.clone()));
        Ok(view)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::viewport::{Geometry, Instance, Ray, SceneStamp, Transform};
    use multicad_core::{
        commands::{Actor, Channel, Session},
        document::Placement,
        model::{BodyOutput, LevelDefinition, SlabDefinition, SlabKind, length},
    };
    use multicad_kernel::{MeshOptions, Solid};

    fn actor() -> Actor {
        Actor::local(Channel::Ui)
    }
    pub(crate) fn building() -> (Session, [EntityId; 2], [EntityId; 2], [EntityId; 2]) {
        build_levels(Session::new(Document::new("Two levels").unwrap()).unwrap())
    }
    fn build_levels(
        mut session: Session,
    ) -> (Session, [EntityId; 2], [EntityId; 2], [EntityId; 2]) {
        let mut levels = [EntityId::nil(); 2];
        let mut bodies = [EntityId::nil(); 2];
        let mut features = [EntityId::nil(); 2];
        for i in 0..2 {
            let (level, prepared) = model::prepare_level(
                &session,
                session.revision(),
                actor(),
                if i == 0 { "Ground" } else { "Upper" },
                &LevelDefinition {
                    elevation: length(i as f64 * 3000.),
                    height: length(3000.),
                    slab_thickness: length(200.),
                },
            )
            .unwrap();
            session.commit(prepared).unwrap();
            let body = EntityId::new();
            let prepared = model::prepare_slab(
                &session,
                session.revision(),
                actor(),
                if i == 0 {
                    "Ground floor"
                } else {
                    "Upper floor"
                },
                &SlabDefinition {
                    room_walls: vec![],
                    pedestal: None,
                    output: BodyOutput { body },
                    level,
                    kind: SlabKind::Slab,
                    outline: vec![
                        [length(0.), length(0.)],
                        [length(1000.), length(0.)],
                        [length(1000.), length(800.)],
                        [length(0.), length(800.)],
                    ],
                    thickness: None,
                    holes: vec![],
                },
                None,
            )
            .unwrap();
            features[i] = prepared.outputs[0].feature;
            session.commit(prepared.prepared).unwrap();
            levels[i] = level;
            bodies[i] = body;
        }
        (session, levels, bodies, features)
    }
    fn scene(session: &Session, bodies: [EntityId; 2], features: [EntityId; 2]) -> Arc<Scene> {
        let geometries = features
            .iter()
            .map(|feature| {
                let solid =
                    Solid::box_named([1000., 800., 200.], *feature, Default::default()).unwrap();
                let mesh = solid.mesh(MeshOptions::default()).unwrap();
                Arc::new(
                    Geometry::new(
                        *feature,
                        mesh.vertices.as_chunks::<3>().0.to_vec(),
                        mesh.indices,
                        mesh.face_indices,
                        solid
                            .topology_snapshot(*feature, session.revision())
                            .unwrap()
                            .elements,
                    )
                    .unwrap(),
                )
            })
            .collect();
        let instances = (0..2)
            .map(|i| Instance {
                id: bodies[i],
                geometry: features[i],
                transform: Transform::from_placement(Placement {
                    translation_mm: [0., 0., i as f64 * 3000. - 200.],
                    ..Default::default()
                })
                .unwrap(),
                color: [120, 130, 140, 255],
            })
            .collect();
        Arc::new(
            Scene::new(
                SceneStamp {
                    document: session.document().id(),
                    revision: session.revision(),
                    generation: 1,
                },
                geometries,
                instances,
            )
            .unwrap(),
        )
    }
    #[test]
    fn level_facts_follow_canonical_edits_and_history_without_changing_membership() {
        let (mut session, levels, bodies, features) = building();
        let mut context = Context::default();
        context.sync(session.document(), session.revision());
        assert_eq!(context.recall.level, Some(levels[0]));
        let facts = context.levels.as_ref().unwrap();
        assert_eq!(facts.rows.len(), 3);
        assert_eq!(facts.rows[1].name, "Upper");
        assert_eq!(facts.rows[1].elevation_mm, Ok(3000.));
        assert_eq!(facts.rows[1].owner, Ok("Two levels".into()));
        assert_eq!(facts.rows[1].members[0].id, bodies[1]);
        assert_eq!(facts.level_for(features[1]), Some(Some(levels[1])));
        let before = session.document().clone();
        context.recall.level = Some(levels[1]);
        let mut value = model::read_level(session.document(), levels[1]).unwrap();
        value.elevation = length(3500.);
        let prepared =
            model::prepare_level_edit(&session, session.revision(), actor(), levels[1], &value)
                .unwrap();
        session.commit(prepared).unwrap();
        context.sync(session.document(), session.revision());
        assert_eq!(context.elevation(), Ok(3500.));
        assert_eq!(
            model::read_slab(session.document(), features[1])
                .unwrap()
                .level,
            levels[1]
        );
        session.undo(session.revision(), actor()).unwrap();
        context.sync(session.document(), session.revision());
        assert_eq!(context.elevation(), Ok(3000.));
        assert_eq!(session.document(), &before);
        session.redo(session.revision(), actor()).unwrap();
        context.sync(session.document(), session.revision());
        assert_eq!(context.elevation(), Ok(3500.));
        assert_eq!(context.recall.level, Some(levels[1]));
    }
    #[test]
    fn plan_preview_of_a_first_level_is_visible_without_changing_the_live_selection() {
        let document = Document::new("First plan level").unwrap();
        let mut context = Context::default();
        let mut camera = Camera::default();
        context.sync(&document, 0);
        context.set_enabled(true, &mut camera);
        context.set_plan(true, &mut camera);

        let (candidate, _, bodies, features) = build_levels(Session::new(document).unwrap());
        let scene = scene(&candidate, bodies, features);
        let levels = Levels::new(candidate.document(), candidate.revision());
        let preview = context.preview_scene(&scene, &levels).unwrap();
        assert_eq!(preview.instances().len(), 1);
        assert_eq!(preview.instances()[0].id, bodies[0]);
        assert_eq!(context.recall.level, None);

        context.sync(candidate.document(), candidate.revision());
        context.recall.level = None;
        let preview = context.preview_scene(&scene, &levels).unwrap();
        assert!(
            preview.instances().is_empty(),
            "honor an explicit World selection"
        );
    }
    #[test]
    fn spatial_guides_label_and_mark_the_true_level_elevations() {
        let (session, [_, upper], _, _) = building();
        let levels = Levels::new(session.document(), session.revision());
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 700.));
        let ctx = egui::Context::default();
        let paint = |camera| {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                levels.paint_guides(ui.painter(), camera, rect, Some(upper));
            });
            output.textures_delta.clear();
            output.shapes
        };
        let camera = Camera {
            target: [500., 400., 1500.],
            scale: 0.1,
            ..Camera::default()
        };
        for view in [
            camera,
            Camera {
                perspective: true,
                yaw: 1.2,
                roll: 0.4,
                scale: 0.13,
                ..camera
            },
        ] {
            let shapes = paint(view);
            let text = |label: &str| {
                shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == label => Some(t),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {label}"))
            };
            for (z, name, elevation, selected) in [
                (0., "Ground", "0 mm", false),
                (3000., "Upper", "3000 mm", true),
            ] {
                let [x, y, _] = view.project([0., 0., z], rect);
                let color = elevation_outline::level_color(selected);
                assert!(
                    shapes
                        .iter()
                        .any(|s| matches!(&s.shape, egui::Shape::Circle(c)
                    if c.center.distance(egui::pos2(x, y)) < 0.01 && c.fill == color))
                );
                let (title, value) = (text(name), text(elevation));
                assert_eq!(title.fallback_color, color);
                assert_eq!(value.fallback_color, color);
                assert!(title.pos.y < value.pos.y && (title.pos.x - value.pos.x).abs() < 0.1);
                assert!(title.galley.job.sections[0].format.font_id.size < 11.);
                assert!(value.galley.job.sections[0].format.font_id.size < 11.);
            }
            assert_ne!(text("Ground").fallback_color, text("Upper").fallback_color);
            assert!(shapes.iter().all(|s| match &s.shape {
                egui::Shape::LineSegment { points, .. } => points[0].distance(points[1]) < 32.,
                egui::Shape::Text(t) => !t.galley.text().contains("Active"),
                _ => true,
            }));
        }
        let hidden = paint(Camera {
            target: [100_000., 0., 0.],
            ..camera
        });
        assert!(
            !hidden
                .iter()
                .any(|s| matches!(s.shape, egui::Shape::Circle(_) | egui::Shape::Text(_)))
        );
    }
    #[test]
    fn plan_filters_draw_and_pick_preserves_hidden_state_native_sources_and_geometry() {
        let (session, levels, bodies, features) = building();
        let scene = scene(&session, bodies, features);
        let ray = Ray::new([500., 400., 5000.], [0., 0., -1.]).unwrap();
        assert_eq!(scene.pick_face(ray).unwrap().instance, bodies[1]);
        let mut context = Context::default();
        context.sync(session.document(), session.revision());
        let mut camera = Camera::default();
        context.set_enabled(true, &mut camera);
        context.set_plan(true, &mut camera);
        let before = session.document().clone();
        let ground = context.scene(&scene).unwrap();
        assert_eq!(ground.instances().len(), 1);
        assert_eq!(ground.pick_face(ray).unwrap().instance, bodies[0]);
        assert_eq!(ground.reference_instances().len(), 2);
        assert!(ground.topology_snapshot(bodies[1]).is_some());
        for (id, geometry) in scene.geometries() {
            assert!(Arc::ptr_eq(geometry, &ground.geometries()[id]));
        }
        assert!(Arc::ptr_eq(&ground, &context.scene(&scene).unwrap()));
        context.recall.level = Some(levels[1]);
        let upper = context.scene(&scene).unwrap();
        assert_eq!(upper.pick_face(ray).unwrap().instance, bodies[1]);
        let already_hidden = scene.visible_subset(&BTreeSet::from([bodies[0]])).unwrap();
        assert!(
            context
                .scene(&already_hidden)
                .unwrap()
                .instances()
                .is_empty()
        );
        context.set_plan(false, &mut camera);
        assert!(Arc::ptr_eq(&scene, &context.scene(&scene).unwrap()));
        assert_eq!(session.document(), &before);
        assert!(
            Levels::new(session.document(), session.revision() + 1)
                .plan_scene(&scene, Some(levels[0]), false)
                .is_err()
        );
    }
    #[test]
    fn a_retained_plan_tool_can_show_unassigned_context_without_changing_level_membership() {
        let (session, _, bodies, features) = building();
        let scene = scene(&session, bodies, features);
        let mut context = Context::default();
        let mut camera = Camera::default();
        context.sync(session.document(), session.revision());
        context.set_enabled(true, &mut camera);
        context.set_plan(true, &mut camera);
        let levels = context.levels.as_mut().unwrap();
        levels.membership.insert(bodies[1], None);

        assert_eq!(context.scene(&scene).unwrap().instances().len(), 1);
        context.set_world_context(true);
        assert_eq!(context.scene(&scene).unwrap().instances().len(), 2);
        assert_eq!(
            context.levels.as_ref().unwrap().level_for(bodies[1]),
            Some(None)
        );
        context.set_world_context(false);
        assert_eq!(context.scene(&scene).unwrap().instances().len(), 1);
    }
    #[test]
    fn repeated_view_and_workspace_switches_restore_both_cameras_without_source_edits() {
        let (session, levels, _, _) = building();
        let before = session.document().clone();
        let mut context = Context::default();
        context.sync(session.document(), session.revision());
        let mut camera = Camera {
            roll: 0.0,
            yaw: 0.8,
            pitch: 0.4,
            scale: 0.1,
            target: [500., 400., 1200.],
            perspective: true,
        };
        let spatial = camera;
        context.set_enabled(true, &mut camera);
        context.set_plan(true, &mut camera);
        assert!(!camera.perspective);
        camera.target[0] = 700.;
        camera.scale = 0.2;
        context.recall.level = Some(levels[1]);
        context.constrain(&mut camera);
        assert_eq!(camera.target[2], 3000.);
        let plan = camera;
        for _ in 0..3 {
            context.set_plan(false, &mut camera);
            assert_eq!(camera, spatial);
            context.set_plan(true, &mut camera);
            assert_eq!(camera, plan);
            context.set_enabled(false, &mut camera);
            assert_eq!(camera, spatial);
            context.set_enabled(true, &mut camera);
            assert_eq!(camera, plan);
        }
        context.restore(
            Recall {
                plan: false,
                level: Some(levels[0]),
            },
            &mut camera,
        );
        assert_eq!(camera, spatial);
        assert_eq!(session.document(), &before);
    }
    #[test]
    fn plan_fit_uses_xy_extents_and_keeps_the_selected_level_elevation() {
        let (session, levels, _, _) = building();
        let mut context = Context::default();
        context.sync(session.document(), session.revision());
        context.recall.level = Some(levels[1]);
        let rect = crate::egui::Rect::from_min_size(
            crate::egui::pos2(240., 100.),
            crate::egui::vec2(625., 500.),
        );
        let camera = context.home_plan(Some([[0., 0., -200.], [10000., 8000., 30000.]]), rect);
        assert_eq!(camera.target, [5000., 4000., 3000.]);
        let a = camera.project([0., 0., 3000.], rect);
        let b = camera.project([10000., 8000., 3000.], rect);
        assert!(rect.contains(crate::egui::pos2(a[0], a[1])));
        assert!(rect.contains(crate::egui::pos2(b[0], b[1])));
        assert!((b[0] - a[0]).abs() > rect.width() * 0.8);
        assert!(!camera.perspective);
    }
    #[test]
    fn missing_recalled_level_reports_repair_instead_of_silently_using_the_first_level() {
        let (session, _, bodies, features) = building();
        let mut context = Context::default();
        let missing = EntityId::new();
        let mut camera = Camera::default();
        context.restore(
            Recall {
                plan: true,
                level: Some(missing),
            },
            &mut camera,
        );
        context.sync(session.document(), session.revision());
        context.set_enabled(true, &mut camera);
        assert_eq!(context.recall.level, Some(missing));
        assert!(context.elevation().unwrap_err().contains("missing"));
        assert!(context.scene(&scene(&session, bodies, features)).is_err());
    }
}

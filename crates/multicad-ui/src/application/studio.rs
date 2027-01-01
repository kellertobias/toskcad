//! Light and camera editing uses the same named scenes as the Blender exporter.
//! Keep rendering off the UI thread, with at most one in-flight frame per studio.
use super::*;
use crate::{
    localization::text,
    viewport::{Scene, SceneStamp, VisibilityFilter},
};
use multicad_core::{
    document::EntityData,
    materials::{self, Appearance},
    model::{self, Projection, RenderCamera, RenderLight, RenderScene},
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, mpsc};
mod canvas;
mod export;
pub use export::{render_scene_png, validate_render_size};
mod finishes;
mod panels;
mod parts;
mod raster;
mod sheet;
#[cfg(test)]
mod tests;
mod tools;

const PREVIEW_PIXELS: usize = 800 * 450;
const INTERACTIVE_PIXELS: usize = 384 * 216;
const STILL: [usize; 2] = [1920, 1080];
type Looks = BTreeMap<EntityId, Appearance>;

/// The camera frame is centered in the image. Only the preview has pixels outside it.
#[derive(Clone, Copy, PartialEq)]
struct RenderArea {
    size: [usize; 2],
    frame: [f64; 2],
    interactive: bool,
}

impl RenderArea {
    fn full(size: [usize; 2]) -> Self {
        Self {
            size,
            frame: size.map(|n| n as f64),
            interactive: false,
        }
    }
}

#[derive(Clone, PartialEq)]
struct Frame {
    area: RenderArea,
    stamp: SceneStamp,
    config: RenderScene,
    draft: Option<(EntityId, Appearance)>,
}
struct Work {
    key: Frame,
    receiver: mpsc::Receiver<Result<egui::ColorImage, String>>,
    export: bool,
}
#[derive(Default, PartialEq, Clone, Copy)]
enum Pick {
    #[default]
    Part,
    Target,
    Light,
    Eye,
}
#[derive(Default, PartialEq, Clone, Copy)]
pub(super) enum Panel {
    Background,
    #[default]
    Camera,
    Lights,
    Surface,
}
#[derive(Default)]
pub(super) struct Studio {
    pub(super) selected: Option<EntityId>,
    name: String,
    config: RenderScene,
    initial: Option<(String, RenderScene)>,
    light: usize,
    pick: Pick,
    pub(super) panel: Panel,
    preset_name: String,
    face: Option<(EntityId, multicad_core::references::GeometryIntent)>,
    draft: Option<(EntityId, Appearance)>,
    part: Option<EntityId>,
    view: VisibilityFilter,
    work: Option<Work>,
    shown: Option<Frame>,
    settling: Option<std::time::Instant>,
    texture: Option<egui::TextureHandle>,
    error: Option<String>,
    size: f64,
    request_png: bool,
    sheet: sheet::Placement,
    revision: Option<u64>,
    rect: Option<egui::Rect>,
}
fn part_id(document: &Document, id: EntityId) -> Option<EntityId> {
    match document.get(id)?.data {
        EntityData::Part { .. } => Some(id),
        EntityData::Instance { component, .. }
            if matches!(document.get(component)?.data, EntityData::Part { .. }) =>
        {
            Some(component)
        }
        _ => None,
    }
}
impl Panel {
    pub(super) fn from_action(id: &str) -> Option<Self> {
        Some(match id {
            "render-background" => Self::Background,
            "render-cameras" => Self::Camera,
            "render-lights" => Self::Lights,
            "render-surface" => Self::Surface,
            _ => return None,
        })
    }
}
impl Studio {
    pub(super) fn select_panel(&mut self, panel: Panel) {
        self.panel = panel;
        self.pick = Pick::Part;
    }
    fn scene(&mut self, p: &Project) -> Result<Option<Arc<Scene>>, String> {
        let Some(scene) = super::render::current_source(p) else {
            return Ok(None);
        };
        let doc = p.session.document();
        let scene = self.render_source(scene, doc, p.session.revision())?;
        Ok(Some(scene))
    }

    fn render_source(
        &mut self,
        source: &Arc<Scene>,
        doc: &Document,
        revision: u64,
    ) -> Result<Arc<Scene>, String> {
        if self.config.parts.is_empty() {
            return self.view.apply(source, doc, revision);
        }
        // Explicit inclusion is independent of Model's visibility toggles.
        if source.stamp().revision != revision || source.stamp().document != doc.id() {
            return Err("Wait for the current model before selecting parts".into());
        }
        if source.instances().len() == source.reference_instances().len() {
            return Ok(source.clone());
        }
        source.visible_subset(&source.reference_instances().iter().map(|i| i.id).collect())
    }

    fn fit(&mut self, scene: &Scene) {
        if let Some([a, b]) = scene.world_bounds() {
            self.size = (0..3)
                .map(|i| (b[i] - a[i]).powi(2))
                .sum::<f64>()
                .sqrt()
                .max(1.);
            let center = std::array::from_fn(|i| a[i].midpoint(b[i]));
            self.config.camera = RenderCamera {
                target_mm: center,
                eye_mm: std::array::from_fn(|i| center[i] + self.size * [0.85, -1.45, 0.8][i]),
                projection: Projection::Perspective { fov_deg: 40. },
            };
        }
    }

    fn select(&mut self, doc: &Document, id: EntityId) -> Result<(), String> {
        let saved = model::read_render_scene(doc, id).map_err(|e| e.to_string())?;
        self.name = doc.get(id).ok_or("Select a saved camera")?.name.clone();
        self.selected = Some(id);
        self.config = saved;
        self.light = 0;
        self.initial = Some((self.name.clone(), self.config.clone()));
        self.pick = Pick::Part;
        self.error = None;
        Ok(())
    }
    fn save(&mut self, session: &mut Session) -> Result<(), String> {
        let (id, edit) = model::prepare_render_scene(
            session,
            session.revision(),
            Actor::local(Channel::Ui),
            self.selected,
            &self.name,
            &self.config,
        )
        .map_err(|e| e.to_string())?;
        session.commit(edit).map_err(|e| e.to_string())?;
        self.select(session.document(), id)
    }

    fn surface_looks(
        &self,
        doc: &Document,
        scene: &Scene,
    ) -> Result<(Looks, BTreeSet<EntityId>), String> {
        let resolver = materials::Resolver::new(doc).map_err(|e| e.to_string())?;
        let mut looks = Looks::new();
        let mut overrides = BTreeSet::new();
        let occurrences = scene
            .instances()
            .iter()
            .filter_map(|instance| part_id(doc, instance.id).map(|p| (instance.id, p)));
        let leaves = scene
            .assembly_evaluation()
            .into_iter()
            .flat_map(|info| &info.leaves)
            .filter_map(|leaf| part_id(doc, leaf.component).map(|p| (p, p)));
        let draft = self.draft.as_ref().filter(|_| self.face.is_none());
        for (id, part) in occurrences.chain(leaves) {
            if let std::collections::btree_map::Entry::Vacant(slot) = looks.entry(id) {
                if draft.is_some_and(|(p, _)| *p == part) || resolver.has_part_appearance(part) {
                    overrides.insert(id);
                }
                let a = match draft {
                    Some((id, draft)) if *id == part => draft.clone(),
                    _ => {
                        resolver
                            .resolve(part)
                            .map_err(|e| e.to_string())?
                            .appearance
                    }
                };
                slot.insert(a);
            }
        }
        Ok((looks, overrides))
    }

    fn render(
        &mut self,
        ctx: &egui::Context,
        scene: &Arc<Scene>,
        doc: &Document,
    ) -> Result<Option<egui::ColorImage>, String> {
        let now = std::time::Instant::now();
        let moving = self
            .work
            .as_ref()
            .map(|w| &w.key)
            .or(self.shown.as_ref())
            .is_some_and(|f| {
                f.config != self.config || f.draft != self.draft || f.stamp != scene.stamp()
            });
        if moving
            && ctx.input(|i| i.pointer.any_down() || i.smooth_scroll_delta != egui::Vec2::ZERO)
        {
            self.settling = Some(now + std::time::Duration::from_millis(125));
        }
        let exporting = self.request_png || self.work.as_ref().is_some_and(|job| job.export);
        let interactive = self.settling.is_some_and(|t| t > now) && !exporting;
        if interactive {
            ctx.request_repaint_after(std::time::Duration::from_millis(45));
        }
        // A resize invalidates the preview, never a pending save of the same scene.
        let area = if exporting {
            RenderArea::full(if self.sheet.pending.is_some() && self.sheet.compact {
                [960, 540]
            } else {
                STILL
            })
        } else {
            RenderArea::preview(self.rect.ok_or("Missing Render viewport")?, interactive)
        };
        let key = Frame {
            area,
            stamp: scene.stamp(),
            config: self.config.clone(),
            draft: self.draft.clone(),
        };
        if let Some(job) = self.work.take() {
            match job.receiver.try_recv() {
                Ok(image) => {
                    if job.export {
                        if job.key != key {
                            return Err(text("Scene changed. Render again to save.").into());
                        }
                        return image.map(Some);
                    }
                    if job.key == key
                        || (interactive && job.key.area == area && job.key.stamp == key.stamp)
                    {
                        ctx.request_repaint();
                        let image = image?;
                        self.shown = Some(job.key);
                        self.texture = Some(ctx.load_texture(
                            "Render preview",
                            image,
                            egui::TextureOptions::LINEAR,
                        ));
                        self.error = None;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => return Err("Render worker stopped".into()),
                Err(mpsc::TryRecvError::Empty) => {
                    self.work = Some(job);
                    return Ok(None);
                }
            }
        }
        let export = self.request_png;
        if !export && self.shown.as_ref() == Some(&key) {
            return Ok(None);
        }
        self.request_png = false;
        self.config.validate().map_err(|e| e.to_string())?;
        let (looks, overrides) = self.surface_looks(doc, scene)?;
        let (sender, receiver) = mpsc::sync_channel(1);
        let source = scene.clone();
        let repaint = ctx.clone();
        let mut config = self.scope(doc, scene)?;
        if let (Some((owner, intent)), Some((_, a))) = (&self.face, &self.draft) {
            finishes::set_face(&mut config, *owner, intent, a.clone());
        }
        std::thread::Builder::new()
            .name("Render frame".into())
            .spawn(move || {
                let result = raster::render(&source, &config, &looks, &overrides, area);
                let _ = sender.send(result);
                repaint.request_repaint();
            })
            .map_err(|e| e.to_string())?;
        self.work = Some(Work {
            key,
            receiver,
            export,
        });
        Ok(None)
    }
}

impl Studio {
    // Limit both rasterization and picking to the same visible occurrences.
    // Saved scenes refer to Parts, whereas a mesh may represent an Instance.
    fn scope(&self, doc: &Document, scene: &Scene) -> Result<RenderScene, String> {
        let mut config = self.config.clone();
        let aids = if config.exclude_aids {
            model::aid_parts(doc)
        } else {
            BTreeSet::new()
        };
        if config.parts.is_empty() && aids.is_empty() {
            return Ok(config);
        }
        let parts: BTreeSet<_> = config.parts.iter().copied().collect();
        let include = |id| !aids.contains(&id) && (parts.is_empty() || parts.contains(&id));
        let mut ids = BTreeSet::new();
        for instance in scene.instances() {
            if part_id(doc, instance.id).is_some_and(include) {
                ids.insert(instance.id);
            }
        }
        for leaf in scene
            .assembly_evaluation()
            .into_iter()
            .flat_map(|info| &info.leaves)
        {
            if include(leaf.component) {
                ids.insert(leaf.component);
            }
        }
        if ids.is_empty() {
            return Err(text("No visible parts in this view").into());
        }
        config.parts = ids.into_iter().collect();
        Ok(config)
    }

    pub(super) fn refresh(&mut self, session: &Session) -> Result<(), String> {
        if self.revision == Some(session.revision()) {
            return Ok(());
        }
        self.revision = Some(session.revision());
        let doc = session.document();
        self.part = self.part.filter(|id| part_id(doc, *id).is_some());
        if !self.dirty() {
            if let Some(id) = self
                .selected
                .filter(|id| doc.get(*id).is_some())
                .or_else(|| model::render_scenes(doc).next().map(|e| e.id))
            {
                self.select(doc, id)?;
            } else if self.selected.is_some() {
                *self = Self::default();
            }
        }
        Ok(())
    }

    fn inspector(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        scene: Option<&Scene>,
    ) -> Result<(), String> {
        let placement_hint = match self.pick {
            Pick::Target => Some("Click a surface to aim the camera."),
            Pick::Eye => Some("Click a surface to place the camera in front of it."),
            Pick::Light => Some("Click a point in the preview."),
            Pick::Part => None,
        };
        if let Some(hint) = placement_hint {
            ui.label(text(hint));
            if ui.button(text("Cancel placement")).clicked() {
                self.pick = Pick::Part;
            }
        }
        self.saved_views(ui, session)?;
        ui.separator();
        match self.panel {
            Panel::Camera => self.camera(ui, scene),
            Panel::Lights => self.lights(ui),
            Panel::Surface => {
                ui.small(text("Select a surface on the left."));
            }
            Panel::Background => self.background(ui),
        }
        if self.draft.is_some() && self.panel != Panel::Surface {
            ui.small(text("Apply or revert the pending Surface edit."));
        }
        Ok(())
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        project: &mut Project,
    ) -> Result<Option<egui::ColorImage>, String> {
        self.refresh(&project.session)?;
        let follow_model = self.config.parts.is_empty();
        let mut scene = self.scene(project)?;
        if let Some(scene) = scene
            .as_ref()
            .filter(|s| s.world_bounds().is_some())
            .or_else(|| super::render::current_source(project))
            && let Some([a, b]) = scene.world_bounds()
        {
            self.size = (0..3)
                .map(|i| (b[i] - a[i]).powi(2))
                .sum::<f64>()
                .sqrt()
                .max(1.);
            if self.initial.is_none() {
                self.fit(scene);
                self.name = tools::camera_name(project.session.document());
                self.initial = Some((self.name.clone(), self.config.clone()));
            }
        }
        if self.initial.is_some() {
            let revision = project.session.revision();
            egui::Panel::left("render-surfaces")
                .exact_size(242.)
                .resizable(false)
                .show(ui, |ui| {
                    crate::theme::sidebar_buttons(ui);
                    controls::inspector_layout(ui);
                    controls::sidebar_heading(ui, text("Surface"), |_| {});
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("surface-tools")
                        .show(ui, |ui| {
                            self.surface(ui, &mut project.session, scene.as_deref())
                        })
                        .inner
                })
                .inner?;
            egui::Panel::right("presentation-tools")
                .exact_size(312.)
                .resizable(false)
                .show(ui, |ui| {
                    crate::theme::sidebar_buttons(ui);
                    controls::inspector_layout(ui);
                    controls::sidebar_heading(ui, text("Render scene"), |ui| {
                        if self.work.is_some() {
                            ui.spinner();
                        }
                    });
                    ui.separator();
                    let busy = self.work.as_ref().is_some_and(|w| w.export) || self.request_png;
                    if controls::inspector_action(
                        ui,
                        text("Save PNG · 1920 × 1080"),
                        scene.is_some() && !busy,
                    )
                    .clicked()
                    {
                        self.request_png = true;
                    }
                    if ui
                        .add_enabled(
                            !busy,
                            egui::Button::selectable(self.sheet.open, text("Place on sheet"))
                                .min_size(egui::vec2(ui.available_width(), 28.)),
                        )
                        .clicked()
                    {
                        self.sheet.open = !self.sheet.open;
                    }
                    if busy {
                        ui.label(text("Rendering still…"));
                    }
                    if let Some(error) = &self.error {
                        ui.colored_label(Color32::LIGHT_RED, error);
                    }
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .show(ui, |ui| {
                            if self.sheet.open {
                                ui.add_enabled_ui(!busy, |ui| {
                                    self.sheet_controls(ui, project, scene.as_deref())
                                })
                                .inner?;
                                ui.separator();
                            }
                            self.inspector(ui, &mut project.session, scene.as_deref())
                        })
                        .inner
                })
                .inner?;
            if project.session.revision() != revision {
                project.editor.reload(&project.session);
                ui.ctx().request_repaint();
                return Ok(None);
            }
        }
        if follow_model != self.config.parts.is_empty() {
            scene = self.scene(project)?;
        }
        let Some(scene) = scene.filter(|s| !s.instances().is_empty()) else {
            ui.centered_and_justified(|ui| {
                let label = if let Some(error) = project.scene.error() {
                    error
                } else if project.scene.pending() {
                    "Preparing model…"
                } else {
                    "Open or create a model with visible parts to start rendering."
                };
                ui.label(text(label));
            });
            return Ok(None);
        };
        let doc = project.session.document();
        if !ui.available_rect_before_wrap().is_positive() {
            self.rect = None;
            return Ok(None);
        }
        self.canvas(ui, &scene, doc)?;
        self.render(ui.ctx(), &scene, doc)
    }
}

impl Application {
    /// The displayed image corresponds to the current document and settings.
    pub fn render_ready(&self) -> bool {
        let p = self.current();
        let s = &p.studio;
        self.mode == Mode::Render
            && s.work.is_none()
            && s.shown.as_ref().is_some_and(|f| {
                s.rect
                    .is_some_and(|rect| f.area == RenderArea::preview(rect, false))
                    && f.stamp.revision == p.session.revision()
                    && f.config == s.config
                    && f.draft == s.draft
            })
    }
    pub(super) fn show_studio(&mut self, ui: &mut egui::Ui) {
        let mut studio = std::mem::take(&mut self.current_mut().studio);
        let result = studio.show(ui, self.current_mut()).and_then(|image| {
            let Some(image) = image else { return Ok(()) };
            if let Some(target) = studio.sheet.pending.take() {
                studio.place_snapshot(self.current_mut(), target, &image)?;
                self.invoke(Command::Mode(Mode::Drawings), &[], Channel::Ui)?;
                ui.ctx().request_repaint();
                return Ok(());
            }
            self.save_render_png(image)
        });
        if result.is_err() && studio.sheet.pending.take().is_some() {
            studio.request_png = false;
            studio.work = None;
        }
        if let Err(e) = result
            && studio.error.as_ref() != Some(&e)
        {
            studio.error = Some(e);
            ui.ctx().request_repaint();
        }
        self.current_mut().studio = studio;
    }
}

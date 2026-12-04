use super::{
    FormStamp, PreviewState, TerminationViewport,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
    outline::{OutlineEditor, OutlineKey, OutlineKind, WallSnapTargets, plan_targets},
    route::{Mode as OutlineSource, RoutePanel},
};
use crate::{controls, egui, localization::text};
use multicad_core::{
    document::{Document, EntityData, EntityId},
    model::{self, *},
    parameters::EvaluatedParameters,
};
use multicad_precision::PortableMath as _;

struct BoxFields {
    id: EntityId,
    center: [DimensionField; 2],
    width: DimensionField,
    depth: DimensionField,
    rotation: f64,
    vertical: bool,
    bottom: DimensionField,
    top: DimensionField,
}
fn mm(value: f64) -> DimensionField {
    DimensionField::from_dimension(&length(value), "mm").expect("literal mm")
}
fn initial_box() -> CompoundCutoutBox {
    CompoundCutoutBox::new(PlanRectangle {
        center: [length(0.), length(0.)],
        width: length(500.),
        depth: length(500.),
        rotation_deg: 0.,
    })
}
impl BoxFields {
    fn source(value: &CompoundCutoutBox) -> Result<Self, String> {
        let field = |value| DimensionField::from_dimension(value, "mm");
        Ok(Self {
            id: value.id,
            center: [
                field(&value.rectangle.center[0])?,
                field(&value.rectangle.center[1])?,
            ],
            width: field(&value.rectangle.width)?,
            depth: field(&value.rectangle.depth)?,
            rotation: value.rectangle.rotation_deg,
            vertical: value.vertical.is_some(),
            bottom: field(
                &value
                    .vertical
                    .as_ref()
                    .map_or(length(0.), |z| z.bottom.clone()),
            )?,
            top: field(
                &value
                    .vertical
                    .as_ref()
                    .map_or(length(3000.), |z| z.top.clone()),
            )?,
        })
    }
    fn value(&self, document: &Document) -> Result<CompoundCutoutBox, String> {
        Ok(CompoundCutoutBox {
            id: self.id,
            rectangle: PlanRectangle {
                center: [
                    self.center[0].resolve(document)?,
                    self.center[1].resolve(document)?,
                ],
                width: self.width.resolve(document)?,
                depth: self.depth.resolve(document)?,
                rotation_deg: self.rotation,
            },
            vertical: self
                .vertical
                .then(|| {
                    Ok::<_, String>(CutoutZRange {
                        bottom: self.bottom.resolve(document)?,
                        top: self.top.resolve(document)?,
                    })
                })
                .transpose()?,
        })
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Placement {
    Idle,
    Add,
    Move,
    Resize,
}
type Diagnostic = Result<(), String>;
pub(super) struct CompoundCutoutPanel {
    stamp: FormStamp,
    id: EntityId,
    name: String,
    route: RoutePanel,
    outline_snap: OutlineEditor,
    targets: WallSnapTargets,
    boxes: Vec<BoxFields>,
    selected: usize,
    receivers: Vec<CompoundCutoutReceiver>,
    choices: Vec<(String, CompoundCutoutReceiver, CompoundReceiverKind)>,
    fixed: bool,
    bottom: DimensionField,
    top: DimensionField,
    levels: Option<CutoutLevelRange>,
    placement: Placement,
    anchor: Option<[f64; 2]>,
    remove: bool,
    diagnostic: Option<(FormStamp, Diagnostic)>,
    source_revision: Option<u64>,
}
impl CompoundCutoutPanel {
    pub fn new(document: &Document) -> Result<Self, String> {
        Self::from_source(
            document,
            EntityId::new(),
            "Compound cutout".into(),
            CompoundCutoutDefinition {
                boxes: vec![initial_box()],
                outline: None,
                receivers: vec![],
                extent: CompoundCutoutExtent::ThroughReceivers,
                levels: None,
            },
            true,
        )
    }
    pub(super) fn with_outline_source(
        document: &Document,
        mode: OutlineSource,
    ) -> Result<Self, String> {
        let mut panel = Self::new(document)?;
        panel.route.activate(mode);
        if panel.route.active() {
            panel.placement = Placement::Idle;
        }
        Ok(panel)
    }
    pub fn existing(document: &Document, id: EntityId) -> Result<Self, String> {
        let source = model::read_compound_cutout(document, id).map_err(|e| e.to_string())?;
        Self::from_source(
            document,
            id,
            document.get(id).ok_or("Cutout is missing")?.name.clone(),
            source,
            false,
        )
    }
    pub(super) fn from_source(
        document: &Document,
        id: EntityId,
        name: String,
        source: CompoundCutoutDefinition,
        placing: bool,
    ) -> Result<Self, String> {
        let mut choices = vec![];
        for entity in document.entities() {
            let EntityData::Part { features, .. } = &entity.data else {
                continue;
            };
            let Some(producer) = features
                .iter()
                .rev()
                .find(|id| {
                    matches!(
                        document.get(**id).map(|entity| &entity.data),
                        Some(EntityData::Feature {
                            suppressed: false,
                            ..
                        })
                    )
                })
                .copied()
            else {
                continue;
            };
            let receiver = source
                .receivers
                .iter()
                .find(|receiver| receiver.target.body == entity.id)
                .cloned()
                .unwrap_or_else(|| {
                    CompoundCutoutReceiver::new(BodyInput {
                        body: entity.id,
                        producer,
                    })
                });
            if let Ok(base) = model::receiver_base(document, &receiver.target) {
                choices.push((entity.name.clone(), receiver, base.kind));
            }
        }
        let (fixed, bottom, top) = match source.extent {
            CompoundCutoutExtent::ThroughReceivers => (false, mm(0.), mm(3000.)),
            CompoundCutoutExtent::Fixed(z) => (
                true,
                DimensionField::from_dimension(&z.bottom, "mm")?,
                DimensionField::from_dimension(&z.top, "mm")?,
            ),
        };
        let mut boxes = source
            .boxes
            .iter()
            .map(BoxFields::source)
            .collect::<Result<Vec<_>, _>>()?;
        if boxes.is_empty() {
            boxes.push(BoxFields::source(&initial_box()).expect("literal box"));
        }
        let mut outline_snap = OutlineEditor::from_mm(OutlineKind::SlabOutline, &[], true);
        outline_snap.ortho = false;
        Ok(Self {
            stamp: FormStamp::new(),
            id,
            name,
            route: RoutePanel::closed_outline(source.outline),
            outline_snap,
            targets: WallSnapTargets::default(),
            boxes,
            selected: 0,
            receivers: source.receivers,
            choices,
            fixed,
            bottom,
            top,
            levels: source.levels,
            placement: if placing {
                Placement::Add
            } else {
                Placement::Idle
            },
            anchor: None,
            remove: false,
            diagnostic: None,
            source_revision: None,
        })
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub fn sync_source(&mut self, session: &multicad_core::commands::Session) {
        if self.source_revision != Some(session.revision()) {
            self.source_revision = Some(session.revision());
            self.diagnostic = None;
            self.targets = plan_targets(session.document(), None).into();
        }
    }
    pub fn label(&self) -> &'static str {
        "Cutout"
    }
    pub fn request(
        &self,
        document: &Document,
        enabled: bool,
    ) -> Result<CompoundCutoutChange, String> {
        if !enabled {
            return Err("Native modeling is unavailable".into());
        }
        self.checked_request(document)
    }
    fn checked_request(&self, document: &Document) -> Result<CompoundCutoutChange, String> {
        if self.remove {
            return Ok(CompoundCutoutChange::Remove(self.id));
        }
        if !self.route.active() && self.placement != Placement::Idle {
            return Err("Finish placing the box in the viewport".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 1000 {
            return Err("Cutout name must contain 1–1000 bytes".into());
        }
        let definition = self.definition(document)?;
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|e| e.to_string())?;
        model::resolve_compound_cutout(document, &parameters, &definition)
            .map_err(|e| e.to_string())?;
        Ok(CompoundCutoutChange::Set(Box::new(CompoundCutoutRequest {
            feature: self.id,
            name: self.name.clone(),
            definition,
        })))
    }
    fn definition(&self, document: &Document) -> Result<CompoundCutoutDefinition, String> {
        let outline = self.route.request()?;
        Ok(CompoundCutoutDefinition {
            boxes: if outline.is_some() {
                vec![]
            } else {
                self.boxes
                    .iter()
                    .map(|item| item.value(document))
                    .collect::<Result<_, _>>()?
            },
            outline,
            receivers: self.receivers.clone(),
            extent: if self.fixed {
                CompoundCutoutExtent::Fixed(CutoutZRange {
                    bottom: self.bottom.resolve(document)?,
                    top: self.top.resolve(document)?,
                })
            } else {
                CompoundCutoutExtent::ThroughReceivers
            },
            levels: self.levels.clone(),
        })
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_layout(ui);
        controls::inspector_tool_label(ui, self.label());
        let mut changed = self.route.show_sources(ui, "Outline source", None);
        ui.separator();
        changed |= self.show_receivers(ui);
        ui.separator();
        changed |= self.show_extent(ui);
        ui.separator();
        changed |= if self.route.active() {
            self.route.show_tools(ui, &mut self.outline_snap)
        } else {
            self.show_boxes(ui)
        };
        egui::CollapsingHeader::new(text("More settings"))
            .id_salt("compound_cutout_settings")
            .show(ui, |ui| {
                ui.label(text("Name"));
                changed |= ui
                    .add(controls::inspector_text_edit(&mut self.name))
                    .changed();
                changed |= self.show_floor_range(ui, document);
                if document.get(self.id).is_some() {
                    changed |= ui
                        .checkbox(
                            &mut self.remove,
                            text("Remove complete cutout from all receiving parts"),
                        )
                        .changed();
                }
            });
        if self
            .diagnostic
            .as_ref()
            .is_none_or(|(stamp, _)| *stamp != self.stamp)
            || changed
        {
            self.diagnostic = Some((self.stamp, self.checked_request(document).map(|_| ())));
        }
        let diagnostic = &self.diagnostic.as_ref().expect("diagnosed").1;
        let valid = diagnostic.is_ok() && enabled;
        if let Err(error) = diagnostic {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        form::preview_status(ui, self.stamp, preview);
        let action = form::actions(ui, valid, changed, self.stamp, preview);
        if action == Some(FormAction::Cancel) {
            return Some(ModelEvent::Cancel);
        }
        if changed {
            self.stamp.changed();
            if action != Some(FormAction::Preview) {
                return Some(ModelEvent::Changed);
            }
        }
        match action {
            Some(FormAction::Preview) => {
                self.request(document, enabled)
                    .ok()
                    .map(|request| ModelEvent::Preview {
                        stamp: self.stamp,
                        request: ModelRequest::CompoundCutout(Box::new(request)),
                    })
            }
            Some(FormAction::Apply) if preview.ready(self.stamp) => Some(ModelEvent::Apply),
            _ => None,
        }
    }

    fn show_receivers(&mut self, ui: &mut egui::Ui) -> bool {
        ui.strong(crate::localization::localized_format!(
            "Receiving parts ({})",
            "Aufnahmebauteile ({})",
            self.receivers.len()
        ));
        let mut changed = false;
        egui::ScrollArea::vertical()
            .id_salt("compound_receivers")
            .max_height(92.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for kind in [CompoundReceiverKind::Wall, CompoundReceiverKind::Slab] {
                    for (name, receiver, receiver_kind) in &self.choices {
                        if *receiver_kind != kind {
                            continue;
                        }
                        let mut selected = self
                            .receivers
                            .iter()
                            .any(|old| old.target.body == receiver.target.body);
                        if ui
                            .push_id(receiver.target.body, |ui| ui.checkbox(&mut selected, name))
                            .inner
                            .changed()
                        {
                            self.receivers
                                .retain(|old| old.target.body != receiver.target.body);
                            if selected {
                                self.receivers.push(receiver.clone());
                            }
                            changed = true;
                        }
                    }
                }
            });
        if self.choices.is_empty() {
            ui.label(crate::localization::text(
                "Create a receiving wall or slab first.",
            ));
        }
        changed
    }

    fn show_extent(&mut self, ui: &mut egui::Ui) -> bool {
        ui.strong(text("Cut extent"));
        let mut changed = ui
            .checkbox(
                &mut self.fixed,
                crate::localization::text("Use fixed bottom and top"),
            )
            .changed();
        if self.fixed {
            changed |= self.bottom.show(
                ui,
                crate::localization::text("Bottom"),
                crate::localization::text("World Z"),
            );
            changed |= self.top.show(
                ui,
                crate::localization::text("Top"),
                crate::localization::text("World Z"),
            );
        } else {
            ui.small(crate::localization::text(
                "Through the complete height of the selected receivers.",
            ));
        }

        changed
    }

    fn show_floor_range(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let mut changed = false;
        let levels: Vec<_> = model::levels(document)
            .map(|entity| (entity.id, entity.name.clone()))
            .collect();
        let mut ranged = self.levels.is_some();
        if levels.is_empty() {
            return false;
        }
        if ui
            .checkbox(&mut ranged, crate::localization::text("Floor level range"))
            .changed()
        {
            self.levels = if ranged {
                levels.first().map(|(id, _)| CutoutLevelRange {
                    from: *id,
                    to: None,
                })
            } else {
                None
            };
            changed = true;
        }
        if let Some(range) = &mut self.levels {
            let mut from = range.from;
            let mut to = range.to.unwrap_or(from);
            let mut range_changed = false;
            for (label, value) in [("From level", &mut from), ("To level", &mut to)] {
                let old = *value;
                ui.label(label);
                egui::ComboBox::from_id_salt(label)
                    .selected_text(
                        levels
                            .iter()
                            .find(|(id, _)| *id == *value)
                            .map_or("Missing level", |(_, name)| name.as_str()),
                    )
                    .show_ui(ui, |ui| {
                        for (id, name) in &levels {
                            ui.selectable_value(value, *id, name);
                        }
                    });
                range_changed |= old != *value;
            }
            if range_changed {
                range.from = from;
                range.to = Some(to);
                changed = true;
            }
            ui.small(crate::localization::text(
                "Receivers remain explicit. Uncheck slabs outside this range.",
            ));
        }
        changed
    }

    fn show_boxes(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        ui.strong(crate::localization::text("Boxes"));
        ui.horizontal_wrapped(|ui| {
            for (index, item) in self.boxes.iter().enumerate() {
                if ui
                    .add_enabled_ui(self.placement != Placement::Add, |ui| {
                        ui.selectable_label(index == self.selected, format!("Box {}", index + 1))
                    })
                    .inner
                    .on_hover_text(item.id.to_string())
                    .clicked()
                {
                    self.selected = index;
                    self.placement = Placement::Idle;
                    self.anchor = None;
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.boxes.len() < MAX_COMPOUND_CUTOUT_BOXES
                        && self.placement == Placement::Idle,
                    egui::Button::new(crate::localization::text("Add box")),
                )
                .clicked()
            {
                self.boxes
                    .push(BoxFields::source(&initial_box()).expect("literal box"));
                self.selected = self.boxes.len() - 1;
                self.placement = Placement::Add;
                self.anchor = None;
                changed = true;
            }
            if ui.button(crate::localization::text("Move box")).clicked() {
                self.placement = Placement::Move;
                self.anchor = None;
                changed = true;
            }
            if ui.button(crate::localization::text("Resize box")).clicked() {
                self.placement = Placement::Resize;
                self.anchor = None;
                changed = true;
            }
            if ui
                .add_enabled(
                    self.boxes.len() > 1,
                    egui::Button::new(crate::localization::text("Remove box")),
                )
                .clicked()
            {
                self.boxes.remove(self.selected);
                self.selected = 0;
                self.placement = Placement::Idle;
                self.anchor = None;
                changed = true;
            }
        });
        ui.small(match self.placement {
            Placement::Add => "Click two opposite box corners in the viewport.",
            Placement::Move => "Click the new box center in the viewport.",
            Placement::Resize => {
                "Click the new opposite corner; the lower-left corner stays fixed."
            }
            Placement::Idle => {
                "Select a box to edit it. Gold wireframes show the complete cutting volume."
            }
        });
        if self.placement != Placement::Idle
            && ui
                .button(crate::localization::text("Finish graphical placement"))
                .clicked()
        {
            self.placement = Placement::Idle;
            self.anchor = None;
            changed = true;
        }
        ui.collapsing("Box dimensions", |ui| {
            if let Some(item) = self.boxes.get_mut(self.selected) {
                changed |= item.center[0].show(
                    ui,
                    crate::localization::text("Center X"),
                    crate::localization::text("World X"),
                );
                changed |= item.center[1].show(
                    ui,
                    crate::localization::text("Center Y"),
                    crate::localization::text("World Y"),
                );
                changed |= item.width.show(
                    ui,
                    crate::localization::text("Width"),
                    crate::localization::text("Local box X"),
                );
                changed |= item.depth.show(
                    ui,
                    crate::localization::text("Depth"),
                    crate::localization::text("Local box Y"),
                );
                changed |= crate::numeric_field::NumericField::new(
                    crate::localization::text("Rotation"),
                    "deg",
                )
                .value(ui, &mut item.rotation, f64::NEG_INFINITY..=f64::INFINITY)
                .input
                .changed();
                changed |= ui
                    .checkbox(
                        &mut item.vertical,
                        crate::localization::text("Override this box's vertical extent"),
                    )
                    .changed();
                if item.vertical {
                    changed |= item.bottom.show(
                        ui,
                        crate::localization::text("Box bottom"),
                        crate::localization::text("World Z"),
                    );
                    changed |= item.top.show(
                        ui,
                        crate::localization::text("Box top"),
                        crate::localization::text("World Z"),
                    );
                }
            }
        });

        changed
    }

    pub(super) fn route_sketch_selection(&self) -> Option<(Option<EntityId>, &[EntityId])> {
        self.route.sketch_selection()
    }

    pub(super) fn select_route_curve(&mut self, sketch: EntityId, curve: EntityId) -> bool {
        let changed = self.route.select(sketch, curve);
        if changed {
            self.stamp.changed();
        }
        changed
    }

    pub(super) fn select_outline(&mut self, sketch: EntityId, curves: Vec<EntityId>) -> bool {
        let changed = self.route.select_outline(sketch, curves);
        if changed {
            self.stamp.changed();
        }
        changed
    }

    pub(super) fn outline_key(&mut self, key: OutlineKey) -> Option<bool> {
        let changed = self.route.key(key)?;
        if changed {
            self.stamp.changed();
        }
        Some(changed)
    }

    fn draw_plane_z(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
        camera: crate::camera::Camera,
    ) -> f64 {
        let target = f64::from(camera.target[2]);
        // A plan may look at a different floor from one of the selected
        // receivers. Draw on the currently viewed plane even in that case.
        if camera.pitch.abs() >= std::f32::consts::FRAC_PI_2 - 1e-4 {
            return target;
        }
        if let Some(range) = &self.levels
            && let Ok(level) = model::resolve_level(document, parameters, range.from)
        {
            return level.elevation_mm;
        }
        self.receivers
            .iter()
            .filter_map(|receiver| model::receiver_base(document, &receiver.target).ok())
            .filter(|base| base.kind == CompoundReceiverKind::Slab)
            .filter_map(|base| {
                let slab = model::read_slab(document, base.feature).ok()?;
                let slab = model::resolve_slab(document, parameters, &slab).ok()?;
                Some(slab.top_mm)
            })
            .min_by(|a, b| (a - target).abs().total_cmp(&(b - target).abs()))
            .unwrap_or(target)
    }

    pub fn viewport(
        &mut self,
        document: &Document,
        parameters: &EvaluatedParameters,
        view: TerminationViewport<'_>,
    ) -> bool {
        if self.route.active() {
            let z = self.draw_plane_z(document, parameters, view.camera);
            let changed = self
                .route
                .viewport(&view, z, &mut self.outline_snap, &self.targets);
            if changed {
                self.stamp.changed();
            }
            return changed;
        }
        let Ok(definition) = self.definition(document) else {
            return false;
        };
        let resolved = model::compound_cutout_layout(document, parameters, &definition).ok();
        let z = resolved.as_ref().map_or(0., |value| value.shared_z_mm[0]);
        let point = view
            .pointer
            .filter(|p| view.rect.contains(*p))
            .and_then(|point| {
                view.camera.on_plane(
                    point,
                    view.rect,
                    multicad_core::sketch::Frame {
                        origin: [0., 0., z],
                        u: [1., 0., 0.],
                        v: [0., 1., 0.],
                        n: [0., 0., 1.],
                    },
                )
            });
        let mut changed = false;
        if view.clicked
            && self.placement != Placement::Idle
            && let Some(point) = point
        {
            let item = &mut self.boxes[self.selected];
            if self.placement == Placement::Move {
                item.center[0].set_literal(point[0], "mm");
                item.center[1].set_literal(point[1], "mm");
                self.placement = Placement::Idle;
                changed = true;
            } else {
                let start = if self.placement == Placement::Resize {
                    resolved
                        .as_ref()
                        .and_then(|value| value.boxes.get(self.selected))
                        .map(|item| item.rectangle.corners()[0])
                } else {
                    self.anchor
                };
                if let Some(start) = start {
                    let angle = if self.placement == Placement::Resize {
                        item.rotation
                    } else {
                        0.
                    };
                    let (s, c) = angle.to_radians().portable_sin_cos();
                    let delta = [point[0] - start[0], point[1] - start[1]];
                    let width = (delta[0] * c + delta[1] * s).abs();
                    let depth = (-delta[0] * s + delta[1] * c).abs();
                    if width > 1e-3 && depth > 1e-3 {
                        item.center[0].set_literal((start[0] + point[0]) / 2., "mm");
                        item.center[1].set_literal((start[1] + point[1]) / 2., "mm");
                        item.width.set_literal(width, "mm");
                        item.depth.set_literal(depth, "mm");
                        item.rotation = angle;
                        self.placement = Placement::Idle;
                        self.anchor = None;
                        changed = true;
                    }
                } else {
                    self.anchor = Some(point);
                    changed = true;
                }
            }
        }
        if changed {
            self.stamp.changed();
        }
        let resolved = self
            .definition(document)
            .ok()
            .and_then(|source| model::compound_cutout_layout(document, parameters, &source).ok());
        if let Some(resolved) = resolved {
            let mut label_bounds: Vec<egui::Rect> = vec![];
            for (index, item) in resolved.boxes.iter().enumerate() {
                let points = item.corners().map(|point| {
                    let p = view.camera.project(point.map(|v| v as f32), view.rect);
                    egui::pos2(p[0], p[1])
                });
                let color = if index == self.selected {
                    egui::Color32::from_rgb(240, 190, 80)
                } else {
                    egui::Color32::from_rgb(150, 165, 180)
                };
                for i in 0..4 {
                    for (a, b) in [(i, (i + 1) % 4), (i + 4, (i + 1) % 4 + 4), (i, i + 4)] {
                        view.painter
                            .line_segment([points[a], points[b]], egui::Stroke::new(1.5, color));
                    }
                }
                let center = view.camera.project(
                    [
                        item.rectangle.center[0] as f32,
                        item.rectangle.center[1] as f32,
                        item.top_mm as f32,
                    ],
                    view.rect,
                );
                let galley = view.painter.layout_no_wrap(
                    format!("Box {}", index + 1),
                    egui::FontId::proportional(12.),
                    color,
                );
                let mut bounds = egui::Rect::from_min_size(
                    egui::pos2(center[0] + 4., center[1] - galley.size().y - 4.),
                    galley.size(),
                );
                for _ in 0..=label_bounds.len() {
                    if !label_bounds
                        .iter()
                        .any(|other| other.expand(2.).intersects(bounds))
                    {
                        break;
                    }
                    bounds = bounds.translate(egui::vec2(0., -galley.size().y - 4.));
                }
                view.painter.rect_filled(
                    bounds.expand(2.),
                    2.,
                    egui::Color32::from_black_alpha(190),
                );
                view.painter.galley(bounds.min, galley, color);
                label_bounds.push(bounds);
            }
        }
        if let Some(start) = self.anchor {
            let p = view
                .camera
                .project([start[0] as f32, start[1] as f32, z as f32], view.rect);
            view.painter.circle_stroke(
                egui::pos2(p[0], p[1]),
                5.,
                egui::Stroke::new(2., egui::Color32::GOLD),
            );
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::commands::{Actor, Channel};
    fn frame(
        panel: &mut CompoundCutoutPanel,
        ctx: &egui::Context,
        document: &Document,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(420., 2600.),
                )),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                panel.show(ui, document, true, PreviewState::Idle);
            },
        );
        output.textures_delta.clear();
        output
    }
    fn click(
        panel: &mut CompoundCutoutPanel,
        ctx: &egui::Context,
        document: &Document,
        label: &str,
    ) {
        let output = frame(panel, ctx, document, vec![]);
        let point = output
            .shapes
            .iter()
            .find_map(|shape| {
                if let egui::epaint::Shape::Text(text) = &shape.shape {
                    (text.galley.job.text == label)
                        .then(|| egui::Rect::from_min_size(text.pos, text.galley.size()).center())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| panic!("Missing painted button {label}"));
        for pressed in [true, false] {
            frame(
                panel,
                ctx,
                document,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    }

    #[test]
    fn standard_cutout_inspector_keeps_common_controls_accessible() {
        let (session, _, _, _) = crate::architecture_view::tests::building();
        let document = session.document();
        let mut panel =
            CompoundCutoutPanel::with_outline_source(document, OutlineSource::Sketch).unwrap();
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(248., 625.));
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                panel.show(ui, document, true, PreviewState::Idle);
            },
        );
        let painted_labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|clip| {
                let egui::Shape::Text(text) = &clip.shape else {
                    return None;
                };
                let center = text.pos + text.galley.size() * 0.5;
                (rect.contains(center) && clip.clip_rect.contains(center))
                    .then(|| text.galley.text())
            })
            .collect();
        for label in [
            "Outline source",
            "Select sketch outline",
            "Draw outline",
            "Receiving parts (0)",
            "Cut extent",
            "Preview",
            "Apply",
            "More settings",
        ] {
            assert!(
                painted_labels.contains(&label),
                "{label} missing from {painted_labels:?}"
            );
        }
        assert!(!painted_labels.contains(&"Floor level range"));
        output.drop_without_applying_deltas();
    }

    #[test]
    fn viewport_outline_rejects_an_open_path_before_closing_and_preparation() {
        let (session, _, _, _) = crate::architecture_view::tests::building();
        let document = session.document();
        let before = document.clone();
        let mut panel =
            CompoundCutoutPanel::with_outline_source(document, OutlineSource::Draw).unwrap();
        panel.receivers = panel
            .choices
            .iter()
            .map(|(_, receiver, _)| receiver.clone())
            .collect();
        let point = |panel: &mut CompoundCutoutPanel, p| {
            super::super::panel_fixture::click(&session, p, |view| {
                panel.viewport(document, session.parameters(), view)
            })
        };
        for [x, y] in [[200., 100.], [550., 100.], [550., 400.], [200., 400.]] {
            assert!(point(&mut panel, [x, y, 0.]), "draw point [{x}, {y}]");
        }
        let Err(error) = panel.request(document, true) else {
            panic!("the open outline preview should be refused")
        };
        assert!(error.to_lowercase().contains("clos"), "{error}");
        assert!(point(&mut panel, [200., 100., 0.]));
        let CompoundCutoutChange::Set(request) = panel.request(document, true).unwrap() else {
            panic!("the closed outline should prepare one cutout")
        };
        assert!(request.definition.boxes.is_empty());
        assert!(
            matches!(request.definition.outline, Some(WallRoute::Drawn { curves }) if curves.len() == 4)
        );
        assert_eq!(document, &before);
    }

    #[test]
    fn painted_box_controls_and_native_viewport_clicks_preserve_one_compound_source() {
        let (session, _, _, _) = crate::architecture_view::tests::building();
        let before = session.document().clone();
        let mut panel = CompoundCutoutPanel::new(session.document()).unwrap();
        panel.receivers = panel
            .choices
            .iter()
            .map(|(_, receiver, _)| receiver.clone())
            .collect();
        let ctx = egui::Context::default();
        let point = |panel: &mut CompoundCutoutPanel, p| {
            super::super::panel_fixture::click(&session, p, |view| {
                panel.viewport(session.document(), session.parameters(), view)
            })
        };
        assert!(point(&mut panel, [200., 100., -200.]));
        assert!(point(&mut panel, [500., 300., -200.]));
        click(&mut panel, &ctx, session.document(), "Add box");
        assert_eq!(panel.boxes.len(), 2);
        assert!(point(&mut panel, [200., 200., -200.]));
        assert!(point(&mut panel, [350., 500., -200.]));
        let change = panel.request(session.document(), true).unwrap();
        let CompoundCutoutChange::Set(request) = &change else {
            panic!()
        };
        assert_eq!(request.definition.boxes.len(), 2);
        assert_eq!(request.definition.receivers.len(), 2);
        let first = request.definition.boxes[0].id;
        let second = request.definition.boxes[1].id;
        let prepared = model::prepare_compound_cutout(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            &change,
        )
        .unwrap();
        let native = multicad_model::Compiler::default()
            .compile(prepared.prepared.document(), session.revision() + 1)
            .unwrap();
        assert_eq!(native.snapshot().bodies.len(), 2);
        click(&mut panel, &ctx, session.document(), "Move box");
        assert!(point(&mut panel, [300., 350., -200.]));
        click(&mut panel, &ctx, session.document(), "Resize box");
        assert!(point(&mut panel, [400., 500., -200.]));
        let source = panel.definition(session.document()).unwrap();
        assert_eq!(source.boxes[0].id, first);
        assert_eq!(source.boxes[1].id, second);
        click(&mut panel, &ctx, session.document(), "Remove box");
        assert_eq!(panel.boxes.len(), 1);
        assert_eq!(panel.boxes[0].id, first);
        assert_eq!(
            session.document(),
            &before,
            "Graphical editing and native Preview must not commit"
        );
    }
}

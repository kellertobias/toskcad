//! Wall inspector: choose or define a reusable wall type, draw the path as
//! the viewport, set explicit instance overrides and place doors and windows
//! by segment and offset. New types and the wall commit in one transaction.
use super::{
    FormStamp, PreviewState, TerminationViewport,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
    opening::door,
    outline::{OutlineEditor, OutlineKey, OutlineKind, WallSnapTargets, plan_targets},
};
use crate::{controls, egui};
use multicad_core::{
    commands::{Actor, PreparationSnapshot, Session},
    constraint_sketch::Dimension,
    document::{Document, EntityId},
    model::{
        self, BodyOutput, Hinge, Justification, ModelPrepared, NewType, NewTypeKind, Opening,
        OpeningKind, OpeningTypeDefinition, Swing, WallChange, WallDefinition, WallRequest,
        WallTypeDefinition, length,
    },
    parameters::Unit,
};

use super::route::RoutePanel;

/// The typed wall intent sent to native preview and Apply.
#[derive(Clone, Debug)]
pub struct WallCommand {
    pub new_types: Vec<NewType>,
    pub construction: Option<model::WallConstructionEdit>,
    pub feature: EntityId,
    pub name: String,
    pub wall: WallDefinition,
    pub editing: bool,
}
impl WallCommand {
    pub(super) fn prepare(&self, session: &Session, actor: Actor) -> Result<ModelPrepared, String> {
        let request;
        let change = if self.editing {
            WallChange::Edit {
                feature: self.feature,
                wall: &self.wall,
            }
        } else {
            request = WallRequest {
                feature: self.feature,
                body: self.wall.output.body,
                name: self.name.clone(),
                wall: self.wall.clone(),
            };
            WallChange::Create(&request)
        };
        model::prepare_wall_construction_change(
            session,
            session.revision(),
            actor,
            &self.new_types,
            &change,
            self.construction.as_ref(),
        )
        .map_err(|e| e.to_string())
    }
    pub fn edit_id(&self) -> Option<EntityId> {
        self.editing.then_some(self.feature)
    }
}

struct OpeningRow {
    id: EntityId,
    /// An existing opening type, or a new one defined here.
    existing: Option<EntityId>,
    door_orientation: Option<model::DoorOrientation>,
    window: bool,
    track: Option<model::TrackDoorStyle>,
    hinge: Hinge,
    swing: Swing,
    /// One-based segment number shown to the user.
    segment: usize,
    offset: DimensionField,
    sized: bool,
    width: DimensionField,
    height: DimensionField,
    sill: DimensionField,
    new_type: EntityId,
}
impl OpeningRow {
    fn new(window: bool) -> Result<Self, String> {
        let (w, h, s) = if window {
            (1200., 1200., 900.)
        } else {
            (900., 2100., 0.)
        };
        Ok(Self {
            id: EntityId::new(),
            existing: None,
            door_orientation: None,
            window,
            track: None,
            hinge: Hinge::Start,
            swing: Swing::Left,
            segment: 1,
            offset: DimensionField::from_dimension(&length(500.), "mm")?,
            sized: false,
            width: DimensionField::from_dimension(&length(w), "mm")?,
            height: DimensionField::from_dimension(&length(h), "mm")?,
            sill: DimensionField::from_dimension(&length(s), "mm")?,
            new_type: EntityId::new(),
        })
    }
}

pub(super) struct WallPanel {
    stamp: FormStamp,
    symbol: crate::symbols::architecture::Binding,
    feature: EntityId,
    body: EntityId,
    editing: bool,
    name: String,
    wall_type: Option<EntityId>,
    new_type: EntityId,
    type_name: String,
    type_height: DimensionField,
    layers: Option<super::wall_layers::LayerEditor>,
    shared_edit: bool,
    layer_placement: model::WallLayerPlacement,
    junction_editor: super::wall_junctions::JunctionEditor,
    types: Vec<(EntityId, String)>,
    source: Option<PreparationSnapshot>,
    impacted: Option<(EntityId, Result<Vec<String>, String>)>,
    thickness: DimensionField,
    height: DimensionField,
    justification: Justification,
    override_size: bool,
    outline: OutlineEditor,
    route: RoutePanel,
    stair_cut: Option<model::StairWallCut>,
    stairs: Vec<(EntityId, String)>,
    tilt_deg: f64,
    automatic_slab: bool,
    /// Snap targets from other walls and slabs, cached per document revision.
    targets: Option<(u64, WallSnapTargets)>,
    /// The wall's resolved construction (thickness, justification, layers),
    /// cached per document revision and form stamp, used to preview and
    /// check the canonical mitered plan while the path is drawn.
    band: Option<(u64, u64, Option<model::ResolvedWall>)>,
    level: Option<EntityId>,
    levels: Vec<(EntityId, String)>,
    base_z: DimensionField,
    openings: Vec<OpeningRow>,
    /// Vertical cutouts are edited with their Room tool; a wall edit keeps them.
    cutouts: Vec<model::VerticalCutout>,
    error: Option<String>,
}
fn literal(d: &Dimension) -> String {
    match d {
        Dimension::Literal { value, .. } => format!("{value}"),
        Dimension::Expression { expression } => expression.text.clone(),
    }
}
fn stairs_with_slabs(document: &Document) -> Vec<(EntityId, String)> {
    model::stairs(document)
        .filter_map(|entity| {
            if matches!(
                &entity.data,
                multicad_core::document::EntityData::Feature {
                    suppressed: true,
                    ..
                }
            ) {
                return None;
            }
            let stair = model::read_stair(document, entity.id).ok()?;
            stair.slab_thickness?;
            let body = document.get(stair.output.body)?;
            Some((entity.id, body.name.clone()))
        })
        .collect()
}
impl WallPanel {
    pub(super) fn seed_new_level(&mut self, level: Option<EntityId>) {
        if !self.editing {
            self.level = level;
        }
    }
    pub fn new(document: &Document, name: String) -> Result<Self, String> {
        let wall_type = model::wall_types(document).next().map(|e| e.id);
        let feature = EntityId::new();
        let body = EntityId::new();
        let symbol = crate::symbols::architecture::Binding::new(
            document,
            multicad_core::symbols::architecture::ArchitectureOutput::Wall { feature, body },
        )?;
        let mut panel = Self {
            stamp: FormStamp::new(),
            symbol,
            feature,
            body,
            editing: false,
            name,
            wall_type,
            new_type: EntityId::new(),
            type_name: "Wall 200".into(),
            type_height: DimensionField::from_dimension(&length(2500.), "mm")?,
            layers: None,
            shared_edit: false,
            layer_placement: Default::default(),
            junction_editor: Default::default(),
            types: model::wall_types(document)
                .map(|e| (e.id, e.name.clone()))
                .collect(),
            source: None,
            impacted: None,
            thickness: DimensionField::from_dimension(&length(200.), "mm")?,
            height: DimensionField::from_dimension(&length(2500.), "mm")?,
            justification: Justification::Center,
            override_size: false,
            outline: OutlineEditor::from_mm(OutlineKind::WallPath, &[[0., 0.], [4000., 0.]], false),
            route: RoutePanel::default(),
            stair_cut: None,
            stairs: stairs_with_slabs(document),
            tilt_deg: 0.,
            automatic_slab: true,
            targets: None,
            band: None,
            level: model::levels(document).next().map(|e| e.id),
            levels: model::levels(document)
                .map(|e| (e.id, e.name.clone()))
                .collect(),
            base_z: DimensionField::from_dimension(&length(0.), "mm")?,
            openings: vec![],
            cutouts: vec![],
            error: None,
        };
        let owned = multicad_core::symbols::owned_entities(document).map_err(|e| e.to_string())?;
        panel.types.retain(|(id, _)| !owned.contains(id));
        if panel.wall_type.is_some_and(|id| owned.contains(&id)) {
            panel.wall_type = panel.types.first().map(|(id, _)| *id);
        }
        panel.outline.start_on_empty_click = true;
        panel.outline.inline_entry = true;
        panel.outline.chain_drawing = true;
        panel.load_type(document)?;
        if panel.wall_type.is_none()
            && let Some(id) = panel.symbol.first()
        {
            panel.symbol.select(document, Some(id))?;
        }
        Ok(panel)
    }
    fn load_type(&mut self, document: &Document) -> Result<(), String> {
        self.shared_edit = false;
        self.impacted = None;
        let Some(id) = self.wall_type else {
            return Ok(());
        };
        self.type_name = document
            .get(id)
            .ok_or("Wall construction is missing")?
            .name
            .clone();
        match model::read_wall_construction(document, id).map_err(|e| e.to_string())? {
            model::WallTypeConstruction::Uniform(ty) => {
                self.layers = None;
                self.thickness = DimensionField::from_dimension(&ty.thickness, "mm")?;
                self.height = DimensionField::from_dimension(&ty.height, "mm")?;
                self.type_height = self.height.clone();
                self.justification = ty.justification;
            }
            model::WallTypeConstruction::Layered(ty) => {
                self.layers = Some(super::wall_layers::LayerEditor::existing(
                    document,
                    &ty.layers,
                    ty.reference,
                )?);
                self.type_height = DimensionField::from_dimension(&ty.height, "mm")?;
                self.height = self.type_height.clone();
            }
        }
        if let (Some(editor), Some(source)) = (&mut self.layers, &self.source) {
            editor.sync_source(source.session());
        }
        Ok(())
    }
    pub fn select_definition(
        &mut self,
        document: &Document,
        definition: EntityId,
    ) -> Result<(), String> {
        self.symbol.select(document, Some(definition))?;
        self.override_size = false;
        self.shared_edit = false;
        self.layer_placement.reference = None;
        self.stamp.changed();
        self.error = None;
        Ok(())
    }
    pub fn sync_source(&mut self, session: &Session) {
        self.symbol.sync_source(session);
        self.outline.sync_source(session);
        self.junction_editor.sync_source(session, self.feature);
        if self
            .source
            .as_ref()
            .is_none_or(|s| s.session().stamp() != session.stamp())
        {
            let owned =
                multicad_core::symbols::owned_entities_in_session(session).unwrap_or_default();
            self.types = model::wall_types(session.document())
                .filter(|e| !owned.contains(&e.id))
                .map(|e| (e.id, e.name.clone()))
                .collect();
            self.stairs = stairs_with_slabs(session.document());
            self.levels = model::levels(session.document())
                .map(|e| (e.id, e.name.clone()))
                .collect();
            self.source = Some(session.preparation_snapshot());
            self.impacted = None;
        }
        if let Some(editor) = &mut self.layers {
            editor.sync_source(session);
        }
    }
    pub fn existing(document: &Document, feature: EntityId, name: String) -> Result<Self, String> {
        let wall = model::read_wall(document, feature).map_err(|e| e.to_string())?;
        let ty =
            model::read_wall_construction(document, wall.wall_type).map_err(|e| e.to_string())?;
        let mut panel = Self::new(document, name)?;
        panel.editing = true;
        panel.feature = feature;
        panel.body = wall.output.body;
        if let Some(binding) = crate::symbols::architecture::Binding::existing(document, feature)? {
            panel.symbol = binding;
        }
        panel.wall_type = Some(wall.wall_type);
        panel.load_type(document)?;
        panel.override_size = wall.thickness.is_some() || wall.height.is_some();
        match ty {
            model::WallTypeConstruction::Uniform(ty) => {
                panel.thickness = DimensionField::from_dimension(
                    wall.thickness.as_ref().unwrap_or(&ty.thickness),
                    "mm",
                )?;
                panel.height = DimensionField::from_dimension(
                    wall.height.as_ref().unwrap_or(&ty.height),
                    "mm",
                )?;
                panel.justification = wall.justification.unwrap_or(ty.justification);
            }
            model::WallTypeConstruction::Layered(ty) => {
                panel.height = DimensionField::from_dimension(
                    wall.height.as_ref().unwrap_or(&ty.height),
                    "mm",
                )?;
                panel.layer_placement = wall
                    .layer_placement
                    .clone()
                    .ok_or("Layer placement is missing")?;
            }
        }
        panel.outline = OutlineEditor::new(OutlineKind::WallPath, &wall.path, wall.closed)?;
        panel.route.restore(wall.route.clone());
        panel.outline.start_on_empty_click = false;
        panel.outline.inline_entry = true;
        panel.outline.chain_drawing = true;
        panel.level = wall.level;
        panel.stair_cut = wall.stair_cut;
        panel.tilt_deg = wall.tilt_deg;
        panel.automatic_slab = wall.automatic_slab;
        panel.base_z = DimensionField::from_dimension(&wall.base_z, "mm")?;
        panel.cutouts = wall.cutouts.clone();
        for o in &wall.openings {
            let t =
                model::read_opening_type(document, o.opening_type).map_err(|e| e.to_string())?;
            let mut row = OpeningRow::new(t.kind.is_window())?;
            row.id = o.id;
            row.existing = Some(o.opening_type);
            row.door_orientation = o.door_orientation;
            row.track = door::track_style(&t.kind);
            row.segment = o.segment + 1;
            row.offset = DimensionField::from_dimension(&o.offset, "mm")?;
            row.sized = o.width.is_some() || o.height.is_some() || o.sill.is_some();
            row.width = DimensionField::from_dimension(o.width.as_ref().unwrap_or(&t.width), "mm")?;
            row.height =
                DimensionField::from_dimension(o.height.as_ref().unwrap_or(&t.height), "mm")?;
            row.sill = DimensionField::from_dimension(o.sill.as_ref().unwrap_or(&t.sill), "mm")?;
            panel.openings.push(row);
        }
        Ok(panel)
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub fn label(&self) -> &'static str {
        "Wall"
    }
    /// World height of the plane the path is drawn on: level plus base.
    fn plane_z(&self, document: &Document, revision: Option<u64>) -> f64 {
        let rebuilt;
        let parameters = if let Some(source) = self.source.as_ref().filter(|s| {
            s.session().document().id() == document.id()
                && revision.is_none_or(|r| r == s.session().revision())
        }) {
            source.session().parameters()
        } else {
            rebuilt = match multicad_core::parameters::evaluate(document) {
                Ok(p) => p,
                Err(_) => return 0.,
            };
            &rebuilt
        };
        let level = self
            .level
            .and_then(|l| model::resolve_level(document, parameters, l).ok())
            .map_or(0., |l| l.elevation_mm);
        let base = self
            .base_z
            .resolve(document)
            .ok()
            .and_then(|d| d.value_in(Unit::Millimeter, Some(parameters)).ok())
            .unwrap_or(0.);
        level + base
    }
    pub(super) fn route_sketch_selection(&self) -> Option<(Option<EntityId>, &[EntityId])> {
        self.route.sketch_selection()
    }

    pub(super) fn select_route_curve(&mut self, sketch: EntityId, curve: EntityId) -> bool {
        let changed = self.route.select(sketch, curve);
        if changed {
            self.stamp.changed();
            self.error = None;
        }
        changed
    }

    pub(super) fn uses_curved_route(&self) -> bool {
        self.route.active()
    }

    /// Draw and edit the path on the plan; returns whether inputs changed.
    pub fn viewport(
        &mut self,
        document: &Document,
        revision: u64,
        view: TerminationViewport<'_>,
    ) -> bool {
        if self.targets.as_ref().is_none_or(|(r, _)| *r != revision) {
            let exclude = self.editing.then_some(self.feature);
            self.targets = Some((revision, plan_targets(document, exclude).into()));
        }
        let z = self.plane_z(document, Some(revision));
        if self.route.active() {
            let (_, targets) = self
                .targets
                .as_ref()
                .expect("wall snap targets are populated");
            let changed = self.route.viewport(&view, z, &mut self.outline, targets);
            if changed {
                self.stamp.changed();
                self.error = None;
            }
            return changed;
        }
        let band = self.band_template(document, revision);
        let check = |points: &[[f64; 2]], closed: bool| match &band {
            Some(template) => wall_plan(template, points, closed).map(|_| ()),
            None => Ok(()),
        };
        let (_, targets) = self
            .targets
            .as_ref()
            .expect("wall snap targets are populated");
        let changed = self.outline.viewport_checked(
            document,
            &view,
            z,
            &targets.corners,
            Some(targets),
            &check,
        );
        if changed {
            self.stamp.changed();
            self.error = None;
        }
        if let (Some(template), Ok(points)) = (&band, self.outline.positions(document)) {
            let (path, closed, pending) = match self.outline.pending_path(&points) {
                Some((path, closed)) if self.outline.drawing() && path.len() > points.len() => {
                    (path, closed, true)
                }
                Some((path, closed)) => (path, closed, false),
                None => (points, self.outline.closed(), false),
            };
            if let Ok(plan) = wall_plan(template, &path, closed) {
                paint_band(&view, z, &plan, closed, pending);
            }
        }
        changed
    }
    /// Route Enter, Escape or Backspace to the path while it captures the
    /// plan; `None` when the key belongs to the form instead.
    pub(super) fn outline_key(&mut self, key: OutlineKey) -> Option<bool> {
        let changed = if self.route.active() {
            self.route.key(key)?
        } else {
            self.outline.key(key)?
        };
        if changed {
            self.stamp.changed();
            self.error = None;
        }
        Some(changed)
    }
    pub(super) fn command_path(&mut self, points: &[[f64; 2]], closed: bool) -> Result<(), String> {
        if self.route.active() {
            return Err("Choose a free plan outline before entering coordinates".into());
        }
        self.outline.command_path(points, closed)?;
        self.stamp.changed();
        self.error = None;
        Ok(())
    }
    /// The Wall tool: nothing is placed until corners are clicked or typed;
    /// the first click sets the start (CAD-427).
    pub(super) fn start_new_path(&mut self) {
        self.outline.set_points(&[], false);
        self.outline.start_drawing();
        self.stamp.changed();
    }
    /// The inline Length/Angle fields beside the pending segment.
    pub(super) fn outline_mut(&mut self) -> &mut OutlineEditor {
        &mut self.outline
    }
    pub(super) fn outline(&self) -> &OutlineEditor {
        &self.outline
    }
    /// The construction the plan preview offsets the path with: the canonical
    /// resolution of this form's wall where its type already exists, else the
    /// uniform thickness and justification typed for a new type.
    fn band_template(&mut self, document: &Document, revision: u64) -> Option<model::ResolvedWall> {
        let key = (revision, self.stamp.revision);
        if let Some((r, s, band)) = &self.band
            && (*r, *s) == key
        {
            return band.clone();
        }
        let rebuilt;
        let parameters = match self.source.as_ref().filter(|s| {
            s.session().document().id() == document.id() && s.session().revision() == revision
        }) {
            Some(source) => source.session().parameters(),
            None => {
                rebuilt = multicad_core::parameters::evaluate(document).ok()?;
                &rebuilt
            }
        };
        let resolved = self.request(document, true).ok().and_then(|command| {
            let mut wall = command.wall;
            wall.path = vec![[length(0.), length(0.)], [length(1000.), length(0.)]];
            wall.closed = false;
            wall.openings.clear();
            wall.cutouts.clear();
            if let Some(placement) = &mut wall.layer_placement {
                placement.junctions.clear();
            }
            model::resolve_wall(document, parameters, &wall).ok()
        });
        let band = resolved.or_else(|| {
            if self.layers.is_some() || self.symbol.active() {
                return None;
            }
            let thickness = self
                .thickness
                .resolve(document)
                .ok()?
                .value_in(Unit::Millimeter, Some(parameters))
                .ok()
                .filter(|t| *t > 0. && t.is_finite())?;
            Some(model::ResolvedWall {
                tilt_deg: 0.,
                junctions: vec![],
                layers: None,
                points: vec![],
                closed: false,
                base_z_mm: 0.,
                thickness_mm: thickness,
                height_mm: 1.,
                justification: self.justification,
                openings: vec![],
                cutouts: vec![],
            })
        });
        self.band = Some((key.0, key.1, band.clone()));
        band
    }
    /// Left/Center/Right relative to the drawing direction, explained with
    /// inside/outside for closed rooms, and a direction reversal that keeps
    /// the wall where it is.
    fn justification_controls(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let mut changed = false;
        let points = self.outline.positions(document).unwrap_or_default();
        let curved = self.route.active();
        let closed = !curved && self.outline.closed();
        let turn = closed.then(|| orientation(&points)).flatten();
        ui.label(crate::localization::text(if curved {
            "Wall alignment"
        } else {
            "Drawn line runs along"
        }));
        ui.horizontal(|ui| {
            for (value, label, hover) in [
                (
                    Justification::Left,
                    side_label(Justification::Left, turn),
                    "The wall lies left of the drawn line, looking from corner 1 toward corner 2; the line is its right face",
                ),
                (
                    Justification::Center,
                    "Center".to_string(),
                    "The drawn line runs along the middle of the wall thickness",
                ),
                (
                    Justification::Right,
                    side_label(Justification::Right, turn),
                    "The wall lies right of the drawn line, looking from corner 1 toward corner 2; the line is its left face",
                ),
            ] {
                let response = ui.selectable_value(&mut self.justification, value, label);
                changed |= response.changed();
                if !curved {
                    response.on_hover_text(hover);
                }
            }
        });
        if curved {
            ui.small(crate::localization::text(
                "Left and right follow the route from start to end. A circular route runs counterclockwise.",
            ));
        } else {
            ui.small(justification_sentence(self.justification, turn));
        }
        let reversible = !curved
            && self.openings.is_empty()
            && self.cutouts.is_empty()
            && self.layer_placement.junctions.is_empty();
        if !self.route.active()
            && ui.add_enabled(
                reversible && points.len() >= 2,
                egui::Button::new(crate::localization::text("Reverse direction")),
            )
            .on_hover_text(
                crate::localization::text("Run the path the other way and swap Left and Right, so the wall stays in place"),
            )
            .on_disabled_hover_text(
                crate::localization::text("Doors, windows, cutouts and joined ends are placed along the current direction; remove them to reverse"),
            )
            .clicked()
        {
            self.outline.reverse();
            self.tilt_deg = -self.tilt_deg;
            self.justification = match self.justification {
                Justification::Left => Justification::Right,
                Justification::Right => Justification::Left,
                Justification::Center => Justification::Center,
            };
            changed = true;
        }
        changed
    }
    pub fn request(&self, document: &Document, enabled: bool) -> Result<WallCommand, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 1000 {
            return Err("Enter a wall name with 1–1000 bytes".into());
        }
        let mut new_types = vec![];
        let wall_type = if let Some(construction) = self.symbol.construction() {
            construction
        } else {
            match self.wall_type {
                Some(id) => id,
                None => {
                    new_types.push(NewType {
                        id: self.new_type,
                        name: self.type_name.clone(),
                        kind: if let Some(editor) = &self.layers {
                            NewTypeKind::LayeredWall(model::LayeredWallTypeDefinition {
                                layers: editor.stack(document)?,
                                height: self.type_height.resolve(document)?,
                                reference: editor.reference,
                            })
                        } else {
                            NewTypeKind::Wall(WallTypeDefinition {
                                thickness: self.thickness.resolve(document)?,
                                height: self.height.resolve(document)?,
                                justification: self.justification,
                                material: None,
                            })
                        },
                    });
                    self.new_type
                }
            }
        };
        let route = self.route.request()?;
        let curved = route.is_some();
        let layered = self.symbol.active() || self.layers.is_some();
        if curved && layered {
            return Err("Choose a uniform construction for the curved wall route".into());
        }
        if !layered && !self.layer_placement.junctions.is_empty() {
            return Err("Remove joined ends explicitly before using a uniform construction".into());
        }
        let overrides =
            !self.symbol.active() && self.override_size && (self.wall_type.is_some() || layered);
        let construction = if self.shared_edit && !self.symbol.active() {
            let editor = self
                .layers
                .as_ref()
                .ok_or("Only layered constructions have shared layer editing")?;
            Some(model::WallConstructionEdit {
                id: self
                    .wall_type
                    .ok_or("Choose the shared construction to edit")?,
                name: self.type_name.clone(),
                value: model::LayeredWallTypeDefinition {
                    layers: editor.stack(document)?,
                    height: self.type_height.resolve(document)?,
                    reference: editor.reference,
                },
            })
        } else {
            None
        };
        let mut openings = vec![];
        for row in &self.openings {
            let opening_type = match row.existing {
                Some(id) => id,
                None => {
                    let width = row.width.resolve(document)?;
                    new_types.push(NewType {
                        id: row.new_type,
                        name: if row.window {
                            format!("Window {}", literal(&width))
                        } else {
                            door::type_name(row.track, &literal(&width))
                        },
                        kind: NewTypeKind::Opening(OpeningTypeDefinition {
                            kind: if row.window {
                                OpeningKind::Window
                            } else if let Some(style) = row.track {
                                OpeningKind::TrackDoor { style }
                            } else {
                                OpeningKind::Door {
                                    hinge: row.hinge,
                                    swing: row.swing,
                                }
                            },
                            width,
                            height: row.height.resolve(document)?,
                            sill: row.sill.resolve(document)?,
                        }),
                    });
                    row.new_type
                }
            };
            let sized = row.existing.is_some() && row.sized;
            let fixed_width = model::read_opening_type(document, opening_type)
                .is_ok_and(|ty| ty.kind.window_panels().is_some());
            openings.push(Opening {
                id: row.id,
                opening_type,
                door_orientation: row.door_orientation,
                segment: row
                    .segment
                    .checked_sub(1)
                    .ok_or("Segments are numbered from 1")?,
                offset: row.offset.resolve(document)?,
                width: (sized && !fixed_width)
                    .then(|| row.width.resolve(document))
                    .transpose()?,
                height: sized.then(|| row.height.resolve(document)).transpose()?,
                sill: sized.then(|| row.sill.resolve(document)).transpose()?,
            });
        }
        Ok(WallCommand {
            new_types,
            construction,
            feature: self.feature,
            name: self.name.clone(),
            editing: self.editing,
            wall: WallDefinition {
                layer_placement: layered.then(|| self.layer_placement.clone()),
                output: BodyOutput { body: self.body },
                wall_type,
                path: if curved {
                    vec![]
                } else {
                    self.outline.dimensions(document)?
                },
                route,
                closed: !curved && self.outline.closed(),
                stair_cut: self.stair_cut,
                tilt_deg: self.tilt_deg,
                automatic_slab: !curved && self.automatic_slab,
                level: self.level,
                base_z: self.base_z.resolve(document)?,
                thickness: (overrides && !layered)
                    .then(|| self.thickness.resolve(document))
                    .transpose()?,
                height: overrides
                    .then(|| self.height.resolve(document))
                    .transpose()?,
                justification: (self.wall_type.is_some() && !layered).then_some(self.justification),
                openings,
                cutouts: self.cutouts.clone(),
            },
        })
    }
    pub fn model_request(
        &self,
        document: &Document,
        enabled: bool,
    ) -> Result<ModelRequest, String> {
        let command = self.request(document, enabled)?;
        if !self.symbol.active() {
            return Ok(ModelRequest::Wall(Box::new(command)));
        }
        let new_opening_types = command
            .new_types
            .iter()
            .filter_map(|ty| match &ty.kind {
                NewTypeKind::Opening(value) => Some(
                    multicad_core::symbols::architecture::ArchitectureOpeningTypeRequest {
                        id: ty.id,
                        name: ty.name.clone(),
                        value: value.clone(),
                    },
                ),
                _ => None,
            })
            .collect();
        let context = multicad_core::symbols::architecture::ArchitectureContext::Wall {
            path: command.wall.path,
            closed: command.wall.closed,
            level: command.wall.level,
            base_z: command.wall.base_z,
            flipped: self.layer_placement.flipped,
            details: Some(
                multicad_core::symbols::architecture::ArchitectureWallDetails {
                    stair_cut: command.wall.stair_cut,
                    clear_stair_cut: command.wall.stair_cut.is_none(),
                    tilt_deg: Some(command.wall.tilt_deg),
                    automatic_slab: Some(command.wall.automatic_slab),
                    openings: Some(command.wall.openings),
                    cutouts: Some(command.wall.cutouts),
                    junctions: Some(self.layer_placement.junctions.clone()),
                    new_opening_types,
                },
            ),
        };
        self.symbol
            .command(document, &self.name, context)
            .map(|command| ModelRequest::SymbolConstruction(Box::new(command)))
    }
    fn construction_controls(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let mut changed = false;
        if self.wall_type.is_none() {
            ui.label(crate::localization::text("Type name"));
            changed |= ui.text_edit_singleline(&mut self.type_name).changed();
            let mut layered = self.layers.is_some();
            if ui
                .checkbox(
                    &mut layered,
                    crate::localization::text("Layered construction"),
                )
                .changed()
            {
                if layered {
                    match super::wall_layers::LayerEditor::new(document) {
                        Ok(mut editor) => {
                            if let Some(source) = &self.source {
                                editor.sync_source(source.session());
                            }
                            self.layers = Some(editor);
                            self.type_height = self.height.clone();
                        }
                        Err(error) => self.error = Some(error),
                    }
                } else {
                    self.layers = None;
                }
                changed = true;
            }
        }
        if self.layers.is_some() {
            if let Some(id) = self.wall_type {
                if !self.shared_edit
                    && ui
                        .button(crate::localization::text("Edit shared construction"))
                        .clicked()
                {
                    self.shared_edit = true;
                    changed = true;
                }
                if self.shared_edit {
                    ui.label(crate::localization::text("Shared type name"));
                    changed |= ui.text_edit_singleline(&mut self.type_name).changed();
                    if self.impacted.as_ref().is_none_or(|(ty, _)| *ty != id) {
                        self.impacted = Some((
                            id,
                            model::wall_construction_users(document, id)
                                .map(|users| {
                                    users
                                        .into_iter()
                                        .map(|user| {
                                            document.get(user.body).map_or_else(
                                                || "Missing wall".into(),
                                                |e| e.name.clone(),
                                            )
                                        })
                                        .collect()
                                })
                                .map_err(|e| e.to_string()),
                        ));
                    }
                    match &self.impacted.as_ref().expect("populated above").1 {
                        Ok(users) => {
                            ui.strong(crate::localization::localized_format!(
                                "Shared edit: {} existing wall(s)",
                                "Gemeinsame Bearbeitung · betroffene vorhandene Wände: {}",
                                users.len()
                            ));
                            for name in users {
                                ui.small(name);
                            }
                            ui.small(crate::localization::text("Preview checks the affected model. Height and reference overrides remain on their instances. Cancel leaves all walls unchanged."));
                        }
                        Err(error) => {
                            ui.colored_label(
                                egui::Color32::LIGHT_RED,
                                crate::localization::feedback(error),
                            );
                        }
                    }
                    if ui
                        .button(crate::localization::text("Discard construction edits"))
                        .clicked()
                    {
                        let instance_height = self.override_size.then(|| self.height.clone());
                        if let Err(error) = self.load_type(document) {
                            self.error = Some(error);
                        }
                        if let Some(height) = instance_height {
                            self.height = height;
                        }
                        changed = true;
                    }
                }
                if ui
                    .button(crate::localization::text("Duplicate as a separate type"))
                    .clicked()
                {
                    self.wall_type = None;
                    self.new_type = EntityId::new();
                    self.shared_edit = false;
                    while self.type_name.len() > 251 {
                        self.type_name.pop();
                    }
                    self.type_name.push_str(" copy");
                    changed = true;
                }
            }
            let editable = self.wall_type.is_none() || self.shared_edit;
            if editable {
                changed |= self.type_height.show(
                    ui,
                    crate::localization::text("Type height"),
                    crate::localization::text(
                        "Shared construction height; instance overrides remain independent",
                    ),
                );
            }
            let editor = self.layers.as_mut().expect("checked above");
            changed |= editor.show(
                ui,
                document,
                self.layer_placement.flipped,
                self.layer_placement.reference,
                editable,
            );
            changed |= ui
                .checkbox(
                    &mut self.layer_placement.flipped,
                    "Flip construction across path",
                )
                .changed();
            ui.label(crate::localization::text("This wall's path reference"));
            let references = editor.references();
            controls::inspector_combo(ui, "wall-layer-reference")
                .selected_text(
                    self.layer_placement
                        .reference
                        .and_then(|r| {
                            references
                                .iter()
                                .find(|(v, _)| *v == r)
                                .map(|(_, name)| name.as_str())
                        })
                        .unwrap_or(if self.layer_placement.reference.is_none() {
                            "Use construction reference"
                        } else {
                            "Missing boundary — repair required"
                        }),
                )
                .show_ui(ui, |ui| {
                    changed |= ui
                        .selectable_value(
                            &mut self.layer_placement.reference,
                            None,
                            "Use construction reference",
                        )
                        .changed();
                    for (reference, label) in &references {
                        changed |= ui
                            .selectable_value(
                                &mut self.layer_placement.reference,
                                Some(*reference),
                                label,
                            )
                            .changed();
                    }
                });
            changed |= ui
                .checkbox(
                    &mut self.override_size,
                    crate::localization::text("Override height for this wall"),
                )
                .changed();
            if self.override_size {
                changed |= self.height.show(
                    ui,
                    crate::localization::text("Wall height"),
                    crate::localization::text("This wall only"),
                );
            }
        } else {
            if self.wall_type.is_none() {
                changed |= self.thickness.show(
                    ui,
                    crate::localization::text("Thickness"),
                    crate::localization::text("Saved with the new reusable type"),
                );
                changed |= self.height.show(
                    ui,
                    crate::localization::text("Height"),
                    crate::localization::text("Saved with the new reusable type"),
                );
            } else {
                changed |= ui
                    .checkbox(
                        &mut self.override_size,
                        "Override thickness and height for this wall",
                    )
                    .changed();
                if self.override_size {
                    changed |= self.thickness.show(
                        ui,
                        crate::localization::text("Thickness"),
                        crate::localization::text("This wall only"),
                    );
                    changed |= self.height.show(
                        ui,
                        crate::localization::text("Height"),
                        crate::localization::text("This wall only"),
                    );
                }
            }
        }
        changed
    }
    fn stair_cut_controls(&mut self, ui: &mut egui::Ui) -> bool {
        use crate::localization::text;
        if self.stairs.is_empty() && self.stair_cut.is_none() {
            return false;
        }
        let current = self.stair_cut.map(|cut| cut.stair);
        let mut selected = current;
        let none = text("No stair cut");
        let label = current.map_or(none, |id| {
            self.stairs
                .iter()
                .find(|(key, _)| *key == id)
                .map_or_else(|| text("Unavailable stair"), |(_, name)| name.as_str())
        });
        ui.label(text("Stair cut"));
        controls::inspector_combo(ui, "wall-stair-cut")
            .selected_text(label)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut selected, None, none);
                for (id, name) in &self.stairs {
                    ui.selectable_value(&mut selected, Some(*id), name);
                }
            });
        let mut changed = selected != current;
        if changed {
            let fit_under = self.stair_cut.is_none_or(|cut| cut.fit_under);
            self.stair_cut = selected.map(|stair| model::StairWallCut { stair, fit_under });
        }
        if let Some(cut) = &mut self.stair_cut {
            changed |= ui
                .radio_value(&mut cut.fit_under, true, text("Fit below slab"))
                .changed();
            changed |= ui
                .radio_value(&mut cut.fit_under, false, text("Trim through stair"))
                .changed();
        }
        changed
    }

    fn junction_controls(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let (changed, align) = self.junction_editor.show(
            ui,
            &mut self.layer_placement.junctions,
            self.symbol.active() || self.layers.is_some(),
            self.outline.closed(),
        );
        if let Some(index) = align {
            let result = (|| -> Result<(), String> {
                let path = self.outline.dimensions(document)?;
                let rebuilt;
                let parameters = if let Some(source) = &self.source {
                    source.session().parameters()
                } else {
                    rebuilt =
                        multicad_core::parameters::evaluate(document).map_err(|e| e.to_string())?;
                    &rebuilt
                };
                let junction = &self.layer_placement.junctions[index];
                let point = junction
                    .aligned_endpoint(document, parameters, &path, self.outline.closed())
                    .map_err(|e| e.to_string())?;
                let corner = match junction.end {
                    model::WallEnd::Start => 0,
                    model::WallEnd::End => path.len() - 1,
                };
                self.outline.set_corner(corner, point);
                Ok(())
            })();
            self.junction_editor.notice = result.err();
        }
        changed
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_layout(ui);
        crate::controls::inspector_tool_label(ui, "Wall");
        ui.strong(crate::localization::text("Layout"));
        ui.small(crate::localization::text(
            "Set where the wall goes with its route, hosting level and alignment.",
        ));
        let allow_curve = !self.symbol.active()
            && self.layers.is_none()
            && self.openings.is_empty()
            && self.cutouts.is_empty()
            && self.layer_placement.junctions.is_empty();
        let mut changed = self.route.show_wall_sources(
            ui,
            (!allow_curve).then_some("Use a uniform wall without openings, cutouts or joined ends"),
        );
        changed |= self.route.show_tools(ui, &mut self.outline);
        let caption = ui.label(crate::localization::text("Wall name"));
        changed |= ui
            .add_enabled(
                !self.editing,
                crate::controls::inspector_text_edit(&mut self.name)
                    .desired_width(ui.available_width()),
            )
            .labelled_by(caption.id)
            .changed();
        ui.label(crate::localization::text("Hosting level"));
        controls::inspector_combo(ui, "wall-level")
            .selected_text(
                self.level
                    .and_then(|id| self.levels.iter().find(|(key, _)| *key == id))
                    .map_or("World plane", |(_, name)| name.as_str()),
            )
            .show_ui(ui, |ui| {
                changed |= ui
                    .selectable_value(
                        &mut self.level,
                        None,
                        crate::localization::text("World plane"),
                    )
                    .changed();
                for (id, name) in &self.levels {
                    changed |= ui
                        .selectable_value(&mut self.level, Some(*id), name)
                        .changed();
                }
            });
        changed |= self.base_z.show(
            ui,
            crate::localization::text("Base elevation"),
            crate::localization::text("Height of the wall base above its level"),
        );
        if !self.route.active() || self.tilt_deg != 0. {
            use crate::localization::text;
            ui.horizontal(|ui|{
                let label=ui.label(text("Wall tilt"));
                changed|=ui.add(egui::DragValue::new(&mut self.tilt_deg).speed(0.1).suffix("°")).labelled_by(label.id)
                    .on_hover_text(text("Positive tilts left along the path. Negative tilts right. Zero is vertical.")).changed();
                if self.tilt_deg!=0. && ui.small_button(text("Vertical")).clicked(){self.tilt_deg=0.;changed=true;}
            });
            if self.tilt_deg != 0. {
                ui.small(text(
                    "Positive tilts left along the path. Negative tilts right. Zero is vertical.",
                ));
            }
        }
        changed |= self.stair_cut_controls(ui);
        if self.layers.is_none() && !self.symbol.active() {
            changed |= self.justification_controls(ui, document);
        }
        if !self.route.active() {
            let plane = format!(
                "the wall base plane (z = {} mm)",
                self.plane_z(document, None)
            );
            changed |= self.outline.show(ui, document, &plane);
            changed |= ui.checkbox(&mut self.automatic_slab, crate::localization::text("Automatic floor slab"))
                .on_hover_text(crate::localization::text("Create a floor when the boundary walls close a room on this level. Clear this setting on a boundary wall to leave the room unfloored."))
                .changed();
            changed |= self.junction_controls(ui, document);
        }
        ui.separator();
        ui.strong(crate::localization::text("Construction"));
        ui.small(crate::localization::text(
            "Choose the wall type, its thickness and height, and any material layers.",
        ));
        match self.symbol.show_choice(ui, document) {
            Ok(value) => changed |= value,
            Err(error) => self.error = Some(error),
        }
        if self.symbol.active() {
            changed |= self.symbol.show_fields(ui);
            changed |= ui
                .checkbox(
                    &mut self.layer_placement.flipped,
                    "Flip construction across path",
                )
                .changed();
        } else {
            ui.label(crate::localization::text("Wall type"));
            let types = &self.types;
            let previous_type = self.wall_type;
            let selected = self
                .wall_type
                .and_then(|id| types.iter().find(|(t, _)| *t == id).map(|(_, n)| n.clone()))
                .unwrap_or_else(|| "New type…".into());
            ui.add_enabled_ui(!self.shared_edit, |ui| {
                controls::inspector_combo(ui, "wall-type")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for (id, name) in types {
                            changed |= ui
                                .selectable_value(&mut self.wall_type, Some(*id), name)
                                .changed();
                        }
                        changed |= ui
                            .selectable_value(
                                &mut self.wall_type,
                                None,
                                crate::localization::text("New type…"),
                            )
                            .changed();
                    });
            });
            if previous_type != self.wall_type {
                if let Err(error) = self.load_type(document) {
                    self.error = Some(error);
                }
                self.override_size = false;
            }
            changed |= self.construction_controls(ui, document);
        }
        if self.route.active() {
            ui.small(crate::localization::text("Curved routes use a uniform wall type and have no segment openings, joined ends or automatic floor slab."));
            return self.show_actions(ui, document, enabled, preview, changed);
        }
        if !self.openings.is_empty() {
            ui.separator();
            ui.strong(crate::localization::text("Existing openings"));
        }
        let opening_types: Vec<_> = model::opening_types(document)
            .map(|e| (e.id, e.name.clone()))
            .collect();
        let mut remove = None;
        for (k, row) in self.openings.iter_mut().enumerate() {
            ui.push_id(row.id, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("{}.", k + 1));
                    let label = row
                        .existing
                        .and_then(|id| {
                            opening_types
                                .iter()
                                .find(|(t, _)| *t == id)
                                .map(|(_, n)| n.clone())
                        })
                        .unwrap_or_else(|| {
                            if row.window {
                                "New window type".into()
                            } else {
                                "New door type".into()
                            }
                        });
                    let previous_type = row.existing;
                    controls::inspector_combo(ui, "opening-type")
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            for (id, name) in &opening_types {
                                changed |= ui
                                    .selectable_value(&mut row.existing, Some(*id), name)
                                    .changed();
                            }
                            changed |= ui
                                .selectable_value(
                                    &mut row.existing,
                                    None,
                                    crate::localization::text("New type…"),
                                )
                                .changed();
                        });
                    if row.existing != previous_type {
                        row.door_orientation = None;
                        if let Some(ty) = row
                            .existing
                            .and_then(|id| model::read_opening_type(document, id).ok())
                        {
                            row.window = ty.kind.is_window();
                            row.track = door::track_style(&ty.kind);
                        }
                    }
                    if ui
                        .small_button(crate::localization::text("Remove"))
                        .clicked()
                    {
                        remove = Some(k);
                    }
                });
                if row.existing.is_none() {
                    ui.horizontal(|ui| {
                        changed |= ui
                            .radio_value(&mut row.window, false, crate::localization::text("Door"))
                            .changed();
                        changed |= ui
                            .radio_value(&mut row.window, true, crate::localization::text("Window"))
                            .changed();
                    });
                    if !row.window {
                        changed |= door::picker(ui, &mut row.track);
                    }
                    if !row.window && row.track.is_none() {
                        ui.horizontal(|ui| {
                            changed |= ui
                                .radio_value(
                                    &mut row.hinge,
                                    Hinge::Start,
                                    crate::localization::text("Hinge at start"),
                                )
                                .changed();
                            changed |= ui
                                .radio_value(
                                    &mut row.hinge,
                                    Hinge::End,
                                    crate::localization::text("Hinge at end"),
                                )
                                .changed();
                        });
                        ui.horizontal(|ui| {
                            changed |= ui
                                .radio_value(
                                    &mut row.swing,
                                    Swing::Left,
                                    crate::localization::text("Opens left"),
                                )
                                .changed();
                            changed |= ui
                                .radio_value(
                                    &mut row.swing,
                                    Swing::Right,
                                    crate::localization::text("Opens right"),
                                )
                                .changed();
                        });
                    }
                }
                changed |= crate::numeric_field::NumericField::new(
                    crate::localization::text("Segment"),
                    "count",
                )
                .value(ui, &mut row.segment, 1..=256)
                .input
                .changed();
                changed |= row.offset.show(
                    ui,
                    crate::localization::text("Offset along segment"),
                    crate::localization::text(
                        "From the segment start point to the opening's start jamb",
                    ),
                );
                let fixed_width = row
                    .existing
                    .and_then(|id| model::read_opening_type(document, id).ok())
                    .is_some_and(|ty| ty.kind.window_panels().is_some());
                if row.existing.is_some() {
                    changed |= ui
                        .checkbox(
                            &mut row.sized,
                            crate::localization::text(if fixed_width {
                                "Override height and sill for this opening"
                            } else {
                                "Override size for this opening"
                            }),
                        )
                        .changed();
                }
                if row.existing.is_none() || row.sized {
                    if !fixed_width {
                        changed |= row.width.show(
                            ui,
                            crate::localization::text("Width"),
                            crate::localization::text("Opening width along the wall"),
                        );
                    }
                    changed |= row.height.show(
                        ui,
                        crate::localization::text("Height"),
                        crate::localization::text("Opening height above its sill"),
                    );
                    changed |= row.sill.show(
                        ui,
                        crate::localization::text("Sill"),
                        crate::localization::text(
                            "Height of the opening bottom above the wall base",
                        ),
                    );
                }
            });
            ui.separator();
        }
        if let Some(k) = remove {
            self.openings.remove(k);
            changed = true;
        }
        if !self.cutouts.is_empty() {
            ui.small(crate::localization::localized_format!("{} vertical cutout(s) are kept. Edit them with Room → Vertical cutout; a path change that no longer fits them is refused.", "Beibehaltene vertikale Ausschnitte: {}. Bearbeitung unter Raum → Vertikaler Ausschnitt. Passt der geänderte Pfad nicht mehr zu den Ausschnitten, wird er nicht übernommen.",
                self.cutouts.len()
            ));
        }
        self.show_actions(ui, document, enabled, preview, changed)
    }

    fn show_actions(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
        changed: bool,
    ) -> Option<ModelEvent> {
        ui.separator();
        form::preview_status(ui, self.stamp, preview);
        let validation = self.model_request(document, enabled);
        if let Err(error) = &validation {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        let action = form::actions(ui, validation.is_ok(), changed, self.stamp, preview);
        if let Some(error) = &self.error {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        if action == Some(FormAction::Cancel) {
            return Some(ModelEvent::Cancel);
        }
        if changed {
            self.stamp.changed();
            self.error = None;
            if action != Some(FormAction::Preview) {
                return Some(ModelEvent::Changed);
            }
        }
        match action {
            Some(FormAction::Preview) => match self.model_request(document, enabled) {
                Ok(request) => Some(ModelEvent::Preview {
                    stamp: self.stamp,
                    request,
                }),
                Err(error) => {
                    self.error = Some(error);
                    None
                }
            },
            Some(FormAction::Apply)
                if preview.ready(self.stamp) && self.model_request(document, enabled).is_ok() =>
            {
                Some(ModelEvent::Apply)
            }
            _ => None,
        }
    }
}

/// The canonical mitered plan of `template`'s construction along `points`.
fn wall_plan(
    template: &model::ResolvedWall,
    points: &[[f64; 2]],
    closed: bool,
) -> Result<model::WallPlan, String> {
    let mut wall = template.clone();
    wall.points = points.to_vec();
    wall.closed = closed;
    if points.len() < if closed { 3 } else { 2 } {
        return Err("The path needs more corners".into());
    }
    wall.plan().map_err(|e| e.to_string())
}
/// `Some(true)` for a counter-clockwise closed path (left is inside).
fn orientation(points: &[[f64; 2]]) -> Option<bool> {
    let n = points.len();
    let area: f64 = (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            a[0] * b[1] - a[1] * b[0]
        })
        .sum();
    (n >= 3 && area.abs() > 1e-6).then_some(area > 0.)
}
fn side_label(side: Justification, counter_clockwise: Option<bool>) -> String {
    let (name, left) = match side {
        Justification::Left => ("Left", true),
        Justification::Right => ("Right", false),
        Justification::Center => return "Center".into(),
    };
    match counter_clockwise {
        Some(ccw) if ccw == left => format!("{name} (inside)"),
        Some(_) => format!("{name} (outside)"),
        None => name.into(),
    }
}
/// What the chosen justification means for this path, in words.
pub(super) fn justification_sentence(
    justification: Justification,
    counter_clockwise: Option<bool>,
) -> String {
    let direction = "Left and right are seen looking along the drawing direction, from corner 1 toward corner 2 (the arrows on the plan).";
    let room = match counter_clockwise {
        Some(true) => " This room is drawn counter-clockwise, so left is inside it.",
        Some(false) => " This room is drawn clockwise, so left is outside it.",
        None => "",
    };
    let what = match justification {
        Justification::Center => {
            "The drawn line is the wall's center line; half the thickness lies on each side."
        }
        Justification::Left => {
            "The wall thickness lies left of the drawn line; the line is the wall's right face."
        }
        Justification::Right => {
            "The wall thickness lies right of the drawn line; the line is the wall's left face."
        }
    };
    format!(
        "{what} {direction}{room} Reverse direction swaps the sides so the wall stays in place."
    )
}
/// Paint the wall's material band from the canonical plan: one mitered quad
/// per segment, the pending segment highlighted, and a direction arrow with
/// L/R side marks on each segment.
fn paint_band(
    view: &TerminationViewport<'_>,
    z: f64,
    plan: &model::WallPlan,
    closed: bool,
    pending: bool,
) {
    let to_screen = |p: [f64; 2]| {
        let s = view
            .camera
            .project([p[0] as f32, p[1] as f32, z as f32], view.rect);
        egui::pos2(s[0], s[1])
    };
    let n = plan.segments.len();
    let (left, right): (Vec<[f64; 2]>, Vec<[f64; 2]>) = if closed {
        let Some(hole) = plan.holes.first() else {
            return;
        };
        if plan
            .outer
            .roles
            .first()
            .is_some_and(|r| r.ends_with("left"))
        {
            (plan.outer.points.clone(), hole.points.clone())
        } else {
            (hole.points.clone(), plan.outer.points.clone())
        }
    } else {
        if plan.outer.points.len() != 2 * (n + 1) {
            return;
        }
        let mut right = plan.outer.points[n + 1..].to_vec();
        right.reverse();
        (plan.outer.points[..=n].to_vec(), right)
    };
    if left.len() < n || right.len() < n {
        return;
    }
    let fill = egui::Color32::from_rgba_unmultiplied(64, 196, 255, 40);
    let fresh = egui::Color32::from_rgba_unmultiplied(255, 176, 64, 60);
    let face = egui::Stroke::new(1., egui::Color32::from_rgb(64, 196, 255));
    let font = egui::FontId::proportional(10.);
    let wrap = |v: &Vec<[f64; 2]>, i: usize| v[i % v.len()];
    for i in 0..n {
        let quad = [
            wrap(&left, i),
            wrap(&left, i + 1),
            wrap(&right, i + 1),
            wrap(&right, i),
        ];
        let color = if pending && i + 1 == n { fresh } else { fill };
        view.painter.add(egui::Shape::convex_polygon(
            quad.iter().map(|p| to_screen(*p)).collect(),
            color,
            egui::Stroke::NONE,
        ));
        view.painter
            .line_segment([to_screen(quad[0]), to_screen(quad[1])], face);
        view.painter
            .line_segment([to_screen(quad[3]), to_screen(quad[2])], face);
        let segment = &plan.segments[i];
        let mid = [
            segment.start[0] + segment.direction[0] * segment.length_mm / 2.,
            segment.start[1] + segment.direction[1] * segment.length_mm / 2.,
        ];
        let (m, ahead) = (
            to_screen(mid),
            to_screen([mid[0] + segment.direction[0], mid[1] + segment.direction[1]]),
        );
        let dir = (ahead - m).normalized();
        if !dir.is_finite() {
            continue;
        }
        let normal = egui::vec2(dir.y, -dir.x);
        let arrow = egui::Stroke::new(1.5, egui::Color32::from_rgb(64, 196, 255));
        let tip = m + dir * 7.;
        view.painter
            .line_segment([tip, tip - dir * 7. + normal * 4.], arrow);
        view.painter
            .line_segment([tip, tip - dir * 7. - normal * 4.], arrow);
        // Screen Y points down, so the screen-left normal is (dy, -dx).
        for (label, side) in [("L", 1.), ("R", -1.)] {
            view.painter.text(
                m + normal * (side * 14.) - dir * 10.,
                egui::Align2::CENTER_CENTER,
                label,
                font.clone(),
                egui::Color32::from_gray(200),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modeling::outline::SegmentField;
    use multicad_core::commands::{Actor, Channel, Session};
    use multicad_model::Compiler;

    #[test]
    fn painted_join_controls_align_only_the_endpoint_and_preview_real_t_contact() {
        use multicad_core::{
            document::{Entity, EntityData, Mutation},
            model::{
                LayeredWallTypeDefinition, WallLayer, WallLayerKind, WallLayerReference,
                WallLayerStack,
            },
        };
        let material = Entity::new(
            "Brick",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [160, 80, 60, 255],
                section_hatch: None,
            },
        );
        let mut session = Session::new(
            Document::new("Join form")
                .unwrap()
                .edited(&[Mutation::Insert(material.clone())])
                .unwrap(),
        )
        .unwrap();
        let actor = || Actor::local(Channel::Ui);
        let (ty, p) = model::prepare_layered_wall_type(
            &session,
            0,
            actor(),
            "Construction",
            &LayeredWallTypeDefinition {
                layers: WallLayerStack {
                    layers: vec![WallLayer {
                        id: EntityId::new(),
                        name: "Brick".into(),
                        role: None,
                        construction: WallLayerKind::Solid {
                            material: material.id,
                            thickness: length(150.),
                        },
                    }],
                },
                height: length(2700.),
                reference: WallLayerReference::Center,
            },
        )
        .unwrap();
        session.commit(p).unwrap();
        let host = model::WallRequest::new(
            "Main",
            WallDefinition {
                stair_cut: None,
                tilt_deg: 0.,
                automatic_slab: false,
                output: BodyOutput {
                    body: EntityId::new(),
                },
                wall_type: ty,
                layer_placement: Some(Default::default()),
                route: None,
                path: vec![[length(0.), length(0.)], [length(4000.), length(0.)]],
                closed: false,
                level: None,
                base_z: length(0.),
                thickness: None,
                height: None,
                justification: None,
                openings: vec![],
                cutouts: vec![],
            },
        );
        let p = model::prepare_wall(&session, session.revision(), actor(), &host).unwrap();
        session.commit(p.prepared).unwrap();
        let mut panel = WallPanel::new(session.document(), "Branch".into()).unwrap();
        panel
            .outline
            .set_points(&[[2000., 3000.], [2050., 80.]], false);
        panel.sync_source(&session);
        let before = session.document().clone();
        let original_start = panel.outline.dimensions(session.document()).unwrap()[0].clone();
        let ctx = egui::Context::default();
        let frame = |panel: &mut WallPanel, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(340., 3000.),
                    )),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    panel.show(ui, session.document(), true, PreviewState::Idle);
                },
            );
            output.textures_delta.clear();
            output
        };
        let click = |panel: &mut WallPanel, label: &str| {
            let output = frame(panel, vec![]);
            let rect = output
                .shapes
                .iter()
                .find_map(|shape| {
                    if let egui::Shape::Text(text) = &shape.shape {
                        (text.galley.text().replace('\n', " ") == label)
                            .then(|| egui::Rect::from_min_size(text.pos, text.galley.size()))
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| panic!("painted control missing: {label}"));
            for pressed in [true, false] {
                frame(
                    panel,
                    vec![
                        egui::Event::PointerMoved(rect.center()),
                        egui::Event::PointerButton {
                            pos: rect.center(),
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
        };
        click(&mut panel, "Add T at end");
        assert_eq!(panel.layer_placement.junctions.len(), 1);
        assert!(
            panel
                .request(session.document(), true)
                .unwrap()
                .prepare(&session, actor())
                .is_err()
        );
        click(&mut panel, "Align endpoint perpendicular to host");
        let points = panel.outline.dimensions(session.document()).unwrap();
        assert_eq!(points[0], original_start);
        assert!(
            (points[1][0]
                .value_in(Unit::Millimeter, Some(session.parameters()))
                .unwrap()
                - 2000.)
                .abs()
                < 1e-6
        );
        assert!(
            points[1][1]
                .value_in(Unit::Millimeter, Some(session.parameters()))
                .unwrap()
                .abs()
                < 1e-6
        );
        let request = panel.request(session.document(), true).unwrap();
        let p = request.prepare(&session, actor()).unwrap();
        let native = Compiler::default()
            .compile(p.prepared.document(), session.revision())
            .unwrap();
        assert!(
            (native.snapshot().shapes[&panel.feature].volume_mm3 - 150. * 2925. * 2700.).abs()
                < 0.01
        );
        assert_eq!(
            session.document(),
            &before,
            "clicks and native preview cannot commit the draft"
        );
    }

    #[test]
    fn layered_form_previews_shared_edits_and_duplicates_without_flattening_saved_walls() {
        use multicad_core::{
            document::{Entity, EntityData, Mutation},
            model::{
                LayeredWallTypeDefinition, WallLayer, WallLayerKind, WallLayerReference,
                WallLayerStack,
            },
            project_file::{self, ProjectFile},
        };
        let material = Entity::new(
            "Brick",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [160, 80, 60, 255],
                section_hatch: None,
            },
        );
        let document = Document::new("Layered forms")
            .unwrap()
            .edited(&[Mutation::Insert(material.clone())])
            .unwrap();
        let mut session = Session::new(document).unwrap();
        let actor = || Actor::local(Channel::Ui);
        let mut value = LayeredWallTypeDefinition {
            layers: WallLayerStack {
                layers: vec![
                    WallLayer {
                        id: EntityId::new(),
                        name: "Brick".into(),
                        role: None,
                        construction: WallLayerKind::Solid {
                            material: material.id,
                            thickness: length(100.),
                        },
                    },
                    WallLayer {
                        id: EntityId::new(),
                        name: "Air".into(),
                        role: None,
                        construction: WallLayerKind::Cavity {
                            thickness: length(30.),
                        },
                    },
                    WallLayer {
                        id: EntityId::new(),
                        name: "Lining".into(),
                        role: None,
                        construction: WallLayerKind::Solid {
                            material: material.id,
                            thickness: length(20.),
                        },
                    },
                ],
            },
            height: length(2700.),
            reference: WallLayerReference::Outside,
        };
        let (ty, p) =
            model::prepare_layered_wall_type(&session, 0, actor(), "Shared exterior", &value)
                .unwrap();
        session.commit(p).unwrap();
        let mut first = WallPanel::new(session.document(), "First wall".into()).unwrap();
        first.sync_source(&session);
        first.layer_placement.flipped = true;
        let before = session.document().clone();
        let command = first.request(session.document(), true).unwrap();
        assert!(command.wall.layer_placement.as_ref().unwrap().flipped);
        assert!(command.wall.thickness.is_none());
        assert!(command.wall.justification.is_none());
        let preview = command.prepare(&session, actor()).unwrap();
        let native = Compiler::default()
            .compile(preview.prepared.document(), session.revision())
            .unwrap();
        assert_eq!(native.snapshot().shapes[&first.feature].solid_count, 2);
        assert_eq!(session.document(), &before);
        drop(preview);
        session
            .commit(command.prepare(&session, actor()).unwrap().prepared)
            .unwrap();
        let mut second = WallPanel::new(session.document(), "Second wall".into()).unwrap();
        second
            .outline
            .set_points(&[[0., 1000.], [3000., 1000.]], false);
        session
            .commit(
                second
                    .request(session.document(), true)
                    .unwrap()
                    .prepare(&session, actor())
                    .unwrap()
                    .prepared,
            )
            .unwrap();
        let mut edit =
            WallPanel::existing(session.document(), first.feature, "First wall".into()).unwrap();
        if let WallLayerKind::Solid { thickness, .. } = &mut value.layers.layers[0].construction {
            *thickness = length(120.);
        }
        edit.layers = Some(
            super::super::wall_layers::LayerEditor::existing(
                session.document(),
                &value.layers,
                value.reference,
            )
            .unwrap(),
        );
        edit.type_height = DimensionField::from_dimension(&length(3000.), "mm").unwrap();
        edit.shared_edit = true;
        let request = edit.request(session.document(), true).unwrap();
        assert!(request.construction.is_some());
        assert!(request.new_types.is_empty());
        let prepared = request.prepare(&session, actor()).unwrap();
        let native = Compiler::default()
            .compile(prepared.prepared.document(), session.revision())
            .unwrap();
        assert!(
            (native.snapshot().shapes[&second.feature].volume_mm3 - 3000. * 140. * 3000.).abs()
                < 0.01
        );
        session.commit(prepared.prepared).unwrap();
        let shared = model::read_wall_construction(session.document(), ty).unwrap();
        let mut private =
            WallPanel::existing(session.document(), first.feature, "First wall".into()).unwrap();
        private.wall_type = None;
        private.new_type = EntityId::new();
        private.type_name = "Private variant".into();
        let private_id = private.new_type;
        let request = private.request(session.document(), true).unwrap();
        assert!(request.construction.is_none());
        assert_eq!(request.new_types.len(), 1);
        let prepared = request.prepare(&session, actor()).unwrap();
        Compiler::default()
            .compile(prepared.prepared.document(), session.revision())
            .unwrap();
        session.commit(prepared.prepared).unwrap();
        assert_eq!(
            model::read_wall(session.document(), first.feature)
                .unwrap()
                .wall_type,
            private_id
        );
        assert_eq!(
            model::read_wall(session.document(), second.feature)
                .unwrap()
                .wall_type,
            ty
        );
        assert_eq!(
            model::read_wall_construction(session.document(), ty).unwrap(),
            shared
        );
        let mut bytes = Vec::new();
        project_file::write(
            &ProjectFile::new(session.document().clone()).unwrap(),
            &mut bytes,
            Default::default(),
        )
        .unwrap();
        let opened = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project;
        let panel =
            WallPanel::existing(&opened.document, first.feature, "First wall".into()).unwrap();
        assert!(panel.layers.is_some());
        assert!(panel.layer_placement.flipped);
        let native = Compiler::default().compile(&opened.document, 0).unwrap();
        assert_eq!(native.snapshot().shapes[&first.feature].solid_count, 2);
    }

    #[test]
    fn panel_defines_types_and_a_wall_that_commit_and_reopen_for_editing() {
        let mut session = Session::new(Document::new("Panel").unwrap()).unwrap();
        let mut panel = WallPanel::new(session.document(), "Wall 1".into()).unwrap();
        assert!(
            panel.wall_type.is_none(),
            "an empty project starts with a new type"
        );
        panel
            .outline
            .set_points(&[[0., 0.], [4000., 0.], [4000., 3000.]], false);
        panel.openings.push(OpeningRow::new(false).unwrap());
        let mut window = OpeningRow::new(true).unwrap();
        window.segment = 2;
        window.offset = DimensionField::from_dimension(&length(1000.), "mm").unwrap();
        panel.openings.push(window);
        let command = panel.request(session.document(), true).unwrap();
        assert_eq!(command.new_types.len(), 3);
        let prepared = command
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        let model = Compiler::default()
            .compile(prepared.prepared.document(), 0)
            .unwrap();
        let feature = prepared.outputs[0].feature;
        let volume = model.snapshot().shapes[&feature].volume_mm3;
        assert!(
            (volume - (7000. * 200. * 2500. - 900. * 200. * 2100. - 1200. * 200. * 1200.)).abs()
                < 1e-3
        );
        session.commit(prepared.prepared).unwrap();

        // Reopened for editing, the same panel reuses the saved types.
        let mut edit = WallPanel::existing(session.document(), feature, "Wall 1".into()).unwrap();
        assert!(edit.openings.iter().all(|o| o.existing.is_some()));
        edit.override_size = true;
        edit.height = DimensionField::from_dimension(&length(3000.), "mm").unwrap();
        let command = edit.request(session.document(), true).unwrap();
        assert!(command.new_types.is_empty());
        assert_eq!(command.edit_id(), Some(feature));
        let prepared = command
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        let model = Compiler::default()
            .compile(prepared.prepared.document(), 1)
            .unwrap();
        let volume = model.snapshot().shapes[&feature].volume_mm3;
        assert!(
            (volume - (7000. * 200. * 3000. - 900. * 200. * 2100. - 1200. * 200. * 1200.)).abs()
                < 1e-3
        );

        // Malformed corner fields are reported, not guessed.
        edit.outline = OutlineEditor::from_mm(OutlineKind::WallPath, &[[0., 0.]], false);
        edit.outline.paste_points("0, 0\n4000, 0").unwrap();
        let mut broken = WallPanel::existing(session.document(), feature, "Wall 1".into()).unwrap();
        broken.outline = OutlineEditor::new(
            OutlineKind::WallPath,
            &[[length(0.), length(0.)], [length(1.), length(0.)]],
            false,
        )
        .unwrap();
        broken.outline.set_text(1, 0, "four");
        assert!(
            broken
                .request(session.document(), true)
                .unwrap_err()
                .contains("Corner 2 x")
        );
    }

    #[test]
    fn uniform_and_layered_rooms_drawn_by_viewport_clicks_preview_and_cancel() {
        use multicad_core::document::{Entity, EntityData, Mutation};
        for layered in [false, true] {
            let material = Entity::new(
                "Brick",
                EntityData::Material {
                    density_kg_m3: None,
                    color_rgba: [160, 80, 60, 255],
                    section_hatch: None,
                },
            );
            let session = Session::new(
                Document::new("Drawn room")
                    .unwrap()
                    .edited(&[Mutation::Insert(material.clone())])
                    .unwrap(),
            )
            .unwrap();
            let document = session.document();
            let mut panel = WallPanel::new(document, "Room".into()).unwrap();
            panel.sync_source(&session);
            if layered {
                let stack = model::WallLayerStack {
                    layers: (0..2)
                        .map(|index| model::WallLayer {
                            id: EntityId::new(),
                            name: format!("Brick {index}"),
                            role: None,
                            construction: model::WallLayerKind::Solid {
                                material: material.id,
                                thickness: length(100.),
                            },
                        })
                        .collect(),
                };
                panel.layers = Some(
                    super::super::wall_layers::LayerEditor::existing(
                        document,
                        &stack,
                        model::WallLayerReference::Center,
                    )
                    .unwrap(),
                );
            }
            panel.outline.start_drawing();
            for raw in [
                [2., 3.],
                [4004., -2.],
                [3998., 3003.],
                [-3., 2996.],
                [4., 4.],
            ] {
                let points = panel.outline.positions(document).unwrap();
                panel.outline.click(raw, &points, &[], 25.);
            }
            assert!(panel.outline.closed() && !panel.outline.capturing());
            let command = panel.request(document, true).unwrap();
            assert!(command.wall.closed);
            let prepared = command
                .prepare(&session, Actor::local(Channel::Ui))
                .unwrap();
            let model = Compiler::default()
                .compile(prepared.prepared.document(), 0)
                .unwrap();
            assert_eq!(
                model.snapshot().shapes[&prepared.outputs[0].feature].solid_count,
                if layered { 2 } else { 1 }
            );
            let volume = model.snapshot().shapes[&prepared.outputs[0].feature].volume_mm3;
            // Centerline perimeter 14 m x 200 mm x 2500 mm.
            assert!((volume - 14000. * 200. * 2500.).abs() < 1e-3, "{volume}");

            // Redrawing then cancelling restores the closed room exactly.
            let before = panel.outline.dimensions(document).unwrap();
            panel.outline.start_drawing();
            panel.outline.click([500., 500.], &[], &[], 25.);
            assert!(panel.outline.cancel());
            assert_eq!(panel.outline.dimensions(document).unwrap(), before);
            assert!(panel.outline.closed());
        }
    }
    #[test]
    fn pinned_wall_inspector_combines_window_context_and_reopens_without_private_editing() {
        use crate::symbols::architecture::test_support;
        use multicad_core::symbols::architecture::ArchitectureRole;
        let actor = || Actor::local(Channel::Ui);
        let (definition, _) = test_support::definition(ArchitectureRole::Wall);
        let (mut session, _) = test_support::consumer(&definition);
        let mut panel = WallPanel::new(session.document(), "Pinned wall".into()).unwrap();
        panel.sync_source(&session);
        assert!(panel.symbol.active());
        assert!(panel.types.is_empty());
        let mut opening = OpeningRow::new(true).unwrap();
        opening.width = DimensionField::from_dimension(&length(600.), "mm").unwrap();
        opening.height = DimensionField::from_dimension(&length(800.), "mm").unwrap();
        opening.sill = DimensionField::from_dimension(&length(900.), "mm").unwrap();
        panel.openings.push(opening);
        let ModelRequest::SymbolConstruction(command) =
            panel.model_request(session.document(), true).unwrap()
        else {
            panic!("A pinned wall cannot become a local type")
        };
        let before = session.document().clone();
        let prepared = command.prepare(&session, actor()).unwrap();
        let native = Compiler::default()
            .compile(prepared.prepared.document(), session.revision())
            .unwrap();
        let volume = native.solid(panel.body).unwrap().volume_mm3().unwrap();
        assert!((volume - 1_238_400_000.).abs() < 0.01, "{volume}");
        assert_eq!(session.document(), &before);
        session.commit(prepared.prepared).unwrap();
        let mut reopened =
            WallPanel::existing(session.document(), panel.feature, "Pinned wall".into()).unwrap();
        reopened.sync_source(&session);
        assert!(reopened.symbol.active());
        assert!(reopened.types.is_empty());
        assert_eq!(reopened.openings.len(), 1);
        let ModelRequest::SymbolConstruction(command) =
            reopened.model_request(session.document(), true).unwrap()
        else {
            panic!("A reopened wall must keep the architectural pin")
        };
        assert_eq!(command.edit_id(), Some(panel.feature));
        let prepared = command.prepare(&session, actor()).unwrap();
        assert_eq!(
            multicad_core::model::read_wall(prepared.prepared.document(), panel.feature)
                .unwrap()
                .openings
                .len(),
            1
        );
        assert!(
            prepared
                .outputs
                .iter()
                .any(|output| output.body == panel.body)
        );
    }

    /// One plan-view frame over the wall panel: hover (and optionally click)
    /// at plan point `at`, with optional key presses, through the same
    /// viewport path the application uses.
    fn plan_frame(
        ctx: &egui::Context,
        panel: &mut WallPanel,
        session: &Session,
        at: [f64; 2],
        clicked: bool,
        keys: &[egui::Key],
    ) -> (bool, egui::FullOutput) {
        let events = keys
            .iter()
            .map(|key| egui::Event::Key {
                key: *key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .collect();
        plan_input(ctx, panel, session, at, clicked, events)
    }
    /// One plan frame with arbitrary input events (typed text, keys).
    fn plan_input(
        ctx: &egui::Context,
        panel: &mut WallPanel,
        session: &Session,
        at: [f64; 2],
        clicked: bool,
        events: Vec<egui::Event>,
    ) -> (bool, egui::FullOutput) {
        plan_input_with(
            ctx,
            panel,
            session,
            at,
            clicked,
            egui::RawInput {
                focused: true,
                events,
                ..Default::default()
            },
        )
    }

    fn plan_input_with(
        ctx: &egui::Context,
        panel: &mut WallPanel,
        session: &Session,
        at: [f64; 2],
        clicked: bool,
        input: egui::RawInput,
    ) -> (bool, egui::FullOutput) {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000., 800.));
        let camera = crate::camera::Camera {
            roll: 0.0,
            yaw: 0.,
            pitch: 1.5,
            scale: 0.1,
            target: [1000., 1000., 0.],
            perspective: false,
        };
        let mut changed = false;
        let mut output = ctx.run_ui(input, |ui| {
            let painter = ui.painter().clone();
            let s = camera.project([at[0] as f32, at[1] as f32, 0.], rect);
            changed = panel.viewport(
                session.document(),
                session.revision(),
                TerminationViewport {
                    scene: None,
                    report: None,
                    camera,
                    rect,
                    pointer: Some(egui::pos2(s[0], s[1])),
                    clicked,
                    painter: &painter,
                    section: None,
                },
            );
        });
        output.textures_delta.clear();
        (changed, output)
    }
    fn filled_quads(output: &egui::FullOutput) -> usize {
        output
            .shapes
            .iter()
            .filter(|shape| {
                matches!(&shape.shape, egui::Shape::Path(path)
                    if path.closed && path.points.len() == 4 && path.fill.a() > 0)
            })
            .count()
    }

    fn floor_test_level(slab_thickness: f64) -> (Session, EntityId) {
        let mut session = Session::new(Document::new("Automatic room floors").unwrap()).unwrap();
        let (level, prepared) = model::prepare_level(
            &session,
            0,
            Actor::local(Channel::Ui),
            "Ground floor",
            &model::LevelDefinition {
                elevation: length(0.),
                height: length(3000.),
                slab_thickness: length(slab_thickness),
            },
        )
        .unwrap();
        session.commit(prepared).unwrap();
        (session, level)
    }

    fn apply_wall_panel(panel: &WallPanel, session: &mut Session) -> EntityId {
        let command = panel.request(session.document(), true).unwrap();
        let prepared = command.prepare(session, Actor::local(Channel::Ui)).unwrap();
        session.commit(prepared.prepared).unwrap();
        command.feature
    }

    #[test]
    fn stair_cut_reopens_in_the_wall_inspector_changes_mode_and_detaches() {
        let (mut session, level) = floor_test_level(200.);
        let prepared = model::prepare_stair(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            "Main stair",
            &model::StairDefinition {
                output: BodyOutput {
                    body: EntityId::new(),
                },
                level,
                to_level: None,
                to_pedestal: None,
                automatic_stairwell: false,
                slab_thickness: Some(length(150.)),
                form: model::StairForm::Straight,
                start: [length(0.), length(0.)],
                direction_deg: 0.,
                width: length(1000.),
                risers: 16,
                going: length(280.),
            },
            None,
        )
        .unwrap();
        let stair = prepared.outputs[0].feature;
        session.commit(prepared.prepared).unwrap();
        let mut panel = WallPanel::new(session.document(), "Wall".into()).unwrap();
        assert_eq!(panel.stairs, vec![(stair, "Main stair".to_owned())]);
        panel.outline.set_points(&[[800., 0.], [3200., 0.]], false);
        panel.stair_cut = Some(model::StairWallCut {
            stair,
            fit_under: true,
        });
        let id = apply_wall_panel(&panel, &mut session);
        let reopen =
            |session: &Session| WallPanel::existing(session.document(), id, "Wall".into()).unwrap();
        let mut edit = reopen(&session);
        let cut = edit.stair_cut.as_mut().unwrap();
        assert_eq!(cut.stair, stair);
        assert!(cut.fit_under);
        cut.fit_under = false;
        assert_eq!(apply_wall_panel(&edit, &mut session), id);
        let mut edit = reopen(&session);
        assert!(!edit.stair_cut.unwrap().fit_under);
        edit.stair_cut = None;
        assert_eq!(apply_wall_panel(&edit, &mut session), id);
        assert!(reopen(&session).stair_cut.is_none());
    }

    #[test]
    fn signed_tilt_reopens_in_the_wall_inspector_and_zero_restores_vertical() {
        let mut s = Session::new(Document::new("Wall tilt").unwrap()).unwrap();
        let mut panel = WallPanel::new(s.document(), "Wall".into()).unwrap();
        panel.outline.set_points(&[[0., 0.], [4000., 0.]], false);
        panel.tilt_deg = -12.5;
        let id = apply_wall_panel(&panel, &mut s);
        let mut edit = WallPanel::existing(s.document(), id, "Wall".into()).unwrap();
        assert_eq!(edit.tilt_deg, -12.5);
        let before = model::read_wall(s.document(), id).unwrap();
        edit.tilt_deg = 0.;
        assert_eq!(apply_wall_panel(&edit, &mut s), id);
        let after = model::read_wall(s.document(), id).unwrap();
        assert_eq!(after.tilt_deg, 0.);
        assert_eq!(after.output, before.output);
        assert_eq!(after.path, before.path);
    }

    #[test]
    fn first_wall_creates_an_active_editable_ground_floor_in_the_same_undo_step() {
        use crate::{
            architecture_view::Context,
            modeling::{
                ArchitectureKind,
                architecture::{ArchitectureCommand, ArchitecturePanel},
            },
        };

        for (elevation, height) in [(0., 2500.), (475., 3200.)] {
            let actor = Actor::local(Channel::Ui);
            let mut session = Session::new(Document::new("First wall").unwrap()).unwrap();
            let mut view = Context::default();
            view.sync(session.document(), session.revision());
            let mut panel = WallPanel::new(session.document(), "First wall".into()).unwrap();
            panel.base_z = DimensionField::from_dimension(&length(elevation), "mm").unwrap();
            panel.height = DimensionField::from_dimension(&length(height), "mm").unwrap();
            let command = panel.request(session.document(), true).unwrap();
            let draft = command.prepare(&session, actor.clone()).unwrap();
            assert!(model::levels(draft.prepared.document()).next().is_some());
            drop(draft);
            assert!(model::levels(session.document()).next().is_none());
            assert_eq!(view.recall.level, None);

            let wall = apply_wall_panel(&panel, &mut session);
            view.sync(session.document(), session.revision());
            assert_eq!(session.revision(), 1);
            let ground = view.recall.level.unwrap();
            let row = &view.levels.as_ref().unwrap().rows[0];
            assert_eq!(row.name, "Ground floor");
            assert_eq!(row.elevation_mm, Ok(elevation));
            assert_eq!(row.members[0].name, "First wall");
            let source = model::read_wall(session.document(), wall).unwrap();
            assert_eq!(source.level, Some(ground));
            assert_eq!(source.base_z, length(0.));
            let resolved =
                model::resolve_wall(session.document(), session.parameters(), &source).unwrap();
            assert_eq!(
                (resolved.base_z_mm, resolved.height_mm),
                (elevation, height)
            );
            Compiler::default()
                .compile(session.document(), session.revision())
                .unwrap();

            session.undo(session.revision(), actor.clone()).unwrap();
            view.sync(session.document(), session.revision());
            assert!(model::levels(session.document()).next().is_none());
            assert!(model::walls(session.document()).next().is_none());
            assert_eq!(view.recall.level, None);
            session.redo(session.revision(), actor.clone()).unwrap();
            view.sync(session.document(), session.revision());
            assert_eq!(view.recall.level, Some(ground));

            let mut second = WallPanel::new(session.document(), "Next wall".into()).unwrap();
            second
                .outline
                .set_points(&[[0., 2000.], [4000., 2000.]], false);
            second.seed_new_level(view.recall.level);
            let second = apply_wall_panel(&second, &mut session);
            assert_eq!(
                model::read_wall(session.document(), second).unwrap().level,
                Some(ground)
            );
            assert_eq!(model::levels(session.document()).count(), 1);

            let mut stair =
                ArchitecturePanel::new(session.document(), "Stair".into(), ArchitectureKind::Stair)
                    .unwrap();
            stair.seed_new_level(session.document(), view.recall.level);
            let ArchitectureCommand::Stair { stair, .. } =
                stair.request(session.document(), true).unwrap()
            else {
                panic!("expected a Stair request")
            };
            assert_eq!(stair.level, ground);

            let mut definition = model::read_level(session.document(), ground).unwrap();
            assert_eq!(definition.height, length(height));
            definition.height = length(3600.);
            let prepared =
                model::prepare_level_edit(&session, session.revision(), actor, ground, &definition)
                    .unwrap();
            session.commit(prepared).unwrap();
            assert_eq!(
                model::read_level(session.document(), ground)
                    .unwrap()
                    .height,
                length(3600.)
            );
            let wall = model::read_wall(session.document(), wall).unwrap();
            assert_eq!(
                model::resolve_wall(session.document(), session.parameters(), &wall)
                    .unwrap()
                    .height_mm,
                height
            );
        }
    }

    #[test]
    fn closing_a_wall_creates_one_native_floor_under_the_walls_and_rebuilds_it_in_place() {
        use multicad_core::project_file::{self, ProjectFile};

        let (mut session, level) = floor_test_level(200.);
        let mut panel = WallPanel::new(session.document(), "Workshop".into()).unwrap();
        panel.sync_source(&session);
        panel.start_new_path();
        let ctx = egui::Context::default();
        for at in [[0., 0.], [4000., 0.], [4000., 3000.], [0., 3000.], [0., 0.]] {
            assert!(plan_frame(&ctx, &mut panel, &session, at, true, &[]).0);
        }
        let revision = session.revision();
        let wall = apply_wall_panel(&panel, &mut session);
        assert_eq!(session.revision(), revision + 1);
        let floor = model::slabs(session.document()).next().unwrap().id;
        let slab = model::read_slab(session.document(), floor).unwrap();
        assert_eq!(slab.room_walls, [wall]);
        assert_eq!(slab.level, level);
        assert_eq!(slab.thickness, None);
        let check_floor = |document: &Document, revision, x_max: f64, thickness: f64| {
            let floors: Vec<_> = model::slabs(document).map(|e| e.id).collect();
            assert_eq!(
                floors,
                [floor],
                "one automatic slab with the original feature ID"
            );
            assert_eq!(
                model::read_slab(document, floor).unwrap().output,
                slab.output
            );
            let native = Compiler::default().compile(document, revision).unwrap();
            let snapshot = native.snapshot();
            assert_eq!(snapshot.bodies[&slab.output.body], floor);
            let shape = &snapshot.shapes[&floor];
            assert_eq!(shape.solid_count, 1);
            for (bound, expected) in [
                (shape.bounds.min, [-100., -100., -thickness]),
                (shape.bounds.max, [x_max, 3100., 0.]),
            ] {
                for (value, expected) in bound.into_iter().zip(expected) {
                    assert!(
                        (value - expected).abs() < 1e-6,
                        "bound {value}, expected {expected}"
                    );
                }
            }
            let expected = (x_max + 100.) * 3200. * thickness;
            let volume = shape.volume_mm3;
            assert!(
                (volume - expected).abs() < 1e-3,
                "volume {volume}, expected {expected}"
            );
        };
        check_floor(session.document(), session.revision(), 4100., 200.);
        session
            .undo(session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        assert!(model::slabs(session.document()).next().is_none());
        assert!(session.document().get(wall).is_none());
        session
            .redo(session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        check_floor(session.document(), session.revision(), 4100., 200.);

        let mut edit = WallPanel::existing(session.document(), wall, "Workshop".into()).unwrap();
        edit.outline
            .set_points(&[[0., 0.], [5000., 0.], [5000., 3000.], [0., 3000.]], true);
        apply_wall_panel(&edit, &mut session);
        check_floor(session.document(), session.revision(), 5100., 200.);

        let mut edited_level = model::read_level(session.document(), level).unwrap();
        edited_level.slab_thickness = length(280.);
        let prepared = model::prepare_level_edit(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            level,
            &edited_level,
        )
        .unwrap();
        session.commit(prepared).unwrap();
        check_floor(session.document(), session.revision(), 5100., 280.);

        let mut bytes = vec![];
        project_file::write(
            &ProjectFile::new(session.document().clone()).unwrap(),
            &mut bytes,
            Default::default(),
        )
        .unwrap();
        let reopened = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap();
        check_floor(&reopened.project.document, 0, 5100., 280.);

        session
            .undo(session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        check_floor(session.document(), session.revision(), 5100., 200.);
    }

    #[test]
    fn shared_wall_boundaries_allow_one_room_to_opt_out_and_stay_unfloored_on_reopen() {
        use multicad_core::project_file::{self, ProjectFile};

        let (mut session, _) = floor_test_level(160.);
        let mut walls = Vec::new();
        for (i, path) in [
            [[0., 0.], [8000., 0.]],
            [[4000., 0.], [4000., 3000.]],
            [[8000., 3000.], [0., 3000.]],
            [[0., 3000.], [0., 0.]],
            [[8000., 0.], [8000., 3000.]],
        ]
        .into_iter()
        .enumerate()
        {
            let mut wall = WallPanel::new(session.document(), format!("Wall {}", i + 1)).unwrap();
            wall.outline.set_points(&path, false);
            walls.push(apply_wall_panel(&wall, &mut session));
            if i < 3 {
                assert!(model::slabs(session.document()).next().is_none());
            }
        }
        let floors: Vec<_> = model::slabs(session.document())
            .map(|entity| {
                (
                    entity.id,
                    model::read_slab(session.document(), entity.id).unwrap(),
                )
            })
            .collect();
        assert_eq!(floors.len(), 2);
        assert!(
            floors
                .iter()
                .all(|(_, slab)| slab.room_walls.contains(&walls[1]))
        );
        let left = floors
            .iter()
            .find(|(_, slab)| slab.room_walls.contains(&walls[3]))
            .unwrap()
            .0;
        let remaining = floors
            .iter()
            .find(|(_, slab)| slab.room_walls.contains(&walls[4]))
            .unwrap()
            .0;
        let native = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let left = &native.snapshot().shapes[&left];
        let right = &native.snapshot().shapes[&remaining];
        // Both independently owned room slabs reach across the full width of
        // the centered shared wall: the bearing strip is x = 3900–4100 mm.
        assert_eq!(left.bounds.min, [-100., -100., -160.]);
        assert_eq!(left.bounds.max, [4100., 3100., 0.]);
        assert_eq!(right.bounds.min, [3900., -100., -160.]);
        assert_eq!(right.bounds.max, [8100., 3100., 0.]);

        let mut edit = WallPanel::existing(session.document(), walls[3], "Wall 4".into()).unwrap();
        edit.automatic_slab = false;
        apply_wall_panel(&edit, &mut session);
        let mut bytes = vec![];
        project_file::write(
            &ProjectFile::new(session.document().clone()).unwrap(),
            &mut bytes,
            Default::default(),
        )
        .unwrap();
        let reopened = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project
        .document;
        assert!(
            !model::read_wall(&reopened, walls[3])
                .unwrap()
                .automatic_slab
        );
        assert_eq!(
            model::slabs(&reopened).map(|e| e.id).collect::<Vec<_>>(),
            [remaining]
        );
        let native = Compiler::default().compile(&reopened, 0).unwrap();
        let shape = &native.snapshot().shapes[&remaining];
        assert_eq!(shape.bounds.min, [3900., -100., -160.]);
        assert_eq!(shape.bounds.max, [8100., 3100., 0.]);
        let volume = shape.volume_mm3;
        assert!((volume - 4200. * 3200. * 160.).abs() < 1e-3, "{volume}");
    }

    #[test]
    fn wall_drawing_snaps_to_saved_and_current_segment_endpoints_and_midpoints() {
        let mut session = Session::new(Document::new("Wall snap targets").unwrap()).unwrap();
        let mut stored = WallPanel::new(session.document(), "Saved wall".into()).unwrap();
        stored
            .outline
            .set_points(&[[2000., -2000.], [5000., -2000.]], false);
        let command = stored.request(session.document(), true).unwrap();
        let prepared = command
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        session.commit(prepared.prepared).unwrap();

        let ctx = egui::Context::default();
        let mut panel = WallPanel::new(session.document(), "New wall".into()).unwrap();
        panel.sync_source(&session);
        panel.start_new_path();
        let target = |ctx, panel: &mut WallPanel, at: [f64; 2], kind| {
            let (_, out) = plan_frame(ctx, panel, &session, [at[0] + 11., at[1] + 23.], false, &[]);
            let points = panel.outline.positions(session.document()).unwrap();
            let (path, closed) = panel.outline.pending_path(&points).unwrap();
            assert_eq!(if closed { path.first() } else { path.last() }, Some(&at));
            assert!(out.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Text(text) if text.galley.text().ends_with(kind)
            )));
        };
        for at in [[2000., -2000.], [5000., -2000.]] {
            target(&ctx, &mut panel, at, "Endpoint");
        }
        target(&ctx, &mut panel, [3500., -2000.], "Midpoint");
        for at in [[0., 0.], [4000., 0.], [4000., 2000.]] {
            assert!(plan_frame(&ctx, &mut panel, &session, at, true, &[]).0);
        }
        target(&ctx, &mut panel, [0., 0.], "close outline");
        target(&ctx, &mut panel, [4000., 0.], "Endpoint");
        target(&ctx, &mut panel, [2000., 0.], "Midpoint");
    }

    #[test]
    fn a_dwelled_wall_corner_guides_the_room_top_to_an_exact_intersection() {
        let mut session = Session::new(Document::new("Wall alignment").unwrap()).unwrap();
        let mut panel = WallPanel::new(session.document(), "Room".into()).unwrap();
        panel.sync_source(&session);
        panel.start_new_path();
        let ctx = egui::Context::default();
        for at in [[0., 0.], [4000., 0.], [4000., 2000.]] {
            assert!(plan_frame(&ctx, &mut panel, &session, at, true, &[]).0);
        }
        let sampled = |panel: &mut WallPanel, time, at, clicked| {
            plan_input_with(
                &ctx,
                panel,
                &session,
                at,
                clicked,
                egui::RawInput {
                    focused: true,
                    time: Some(time),
                    ..Default::default()
                },
            )
        };
        sampled(&mut panel, 10., [0., 0.], false);
        sampled(&mut panel, 10.6, [0., 0.], false);
        let (_, out) = sampled(&mut panel, 10.7, [43., 2024.], false);
        let dots: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle)
                    if circle.fill == crate::viewport::GUIDE_COLOR.gamma_multiply(0.35) =>
                {
                    Some(circle.center)
                }
                _ => None,
            })
            .collect();
        assert!(
            dots.iter()
                .any(|a| dots.iter().any(|b| a.x == b.x && (a.y - b.y).abs() > 15.))
        );
        assert!(
            dots.iter()
                .any(|a| dots.iter().any(|b| a.y == b.y && (a.x - b.x).abs() > 15.))
        );
        let points = panel.outline.positions(session.document()).unwrap();
        let (preview, _) = panel.outline.pending_path(&points).unwrap();
        assert_eq!(preview.last(), Some(&[0., 2000.]));

        assert!(sampled(&mut panel, 10.8, [43., 2024.], true).0);
        plan_frame(
            &ctx,
            &mut panel,
            &session,
            [43., 2024.],
            false,
            &[egui::Key::Enter],
        );
        let command = panel.request(session.document(), true).unwrap();
        let prepared = command
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        session.commit(prepared.prepared).unwrap();
        let wall = model::read_wall(session.document(), command.feature).unwrap();
        assert_eq!(wall.path.last(), Some(&[length(0.), length(2000.)]));
    }

    #[test]
    fn wall_corners_stay_visible_in_the_plan_without_an_inspector_list() {
        let session = Session::new(Document::new("Wall corner controls").unwrap()).unwrap();
        let mut panel = WallPanel::new(session.document(), "Wall".into()).unwrap();
        panel.sync_source(&session);
        panel.start_new_path();
        let ctx = egui::Context::default();
        let inspector = egui::Context::default();
        let corners = [[-2540., 1270.], [0., 1270.], [0., -1270.]];
        let labels = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        for (index, point) in corners.into_iter().enumerate() {
            let (changed, mut view) = plan_frame(&ctx, &mut panel, &session, point, true, &[]);
            assert!(changed);
            assert_eq!(
                panel.outline.positions(session.document()).unwrap(),
                corners[..=index]
            );
            assert!(labels(&view).contains(&(index + 1).to_string()));
            view.textures_delta.clear();
        }
        let output = inspector.run_ui(egui::RawInput::default(), |ui| {
            panel.show(ui, session.document(), true, PreviewState::Idle);
        });
        let labels = labels(&output);
        for label in [
            "Corner",
            "Corner 1",
            "Corner 2",
            "Corner 3",
            "Add door",
            "Add window",
        ] {
            assert!(
                !labels.iter().any(|text| text == label),
                "unexpected {label}"
            );
        }
        output.drop_without_applying_deltas();
    }

    #[test]
    fn clicked_wall_path_previews_each_pending_segment_and_builds_one_mitered_left_wall() {
        let mut session = Session::new(Document::new("Wall path").unwrap()).unwrap();
        let actor = || Actor::local(Channel::Ui);
        let mut panel = WallPanel::new(session.document(), "Wall path".into()).unwrap();
        panel.sync_source(&session);
        let ctx = egui::Context::default();
        // Hovering before any click shows the default wall's band only.
        let (_, output) = plan_frame(&ctx, &mut panel, &session, [-2000., 2000.], false, &[]);
        assert_eq!(filled_quads(&output), 1);
        assert!(!panel.outline.capturing());
        // A click on empty plan space starts a new path at that point.
        let (changed, _) = plan_frame(&ctx, &mut panel, &session, [-2000., 2000.], true, &[]);
        assert!(changed && panel.outline.drawing());
        assert_eq!(panel.outline.len(), 1);
        // The pending segment follows the pointer as a canonical wall band.
        let (_, output) = plan_frame(&ctx, &mut panel, &session, [3000., 2000.], false, &[]);
        assert_eq!(filled_quads(&output), 1, "the pending segment is previewed");
        let points = panel.outline.positions(session.document()).unwrap();
        assert_eq!(
            panel.outline.pending_path(&points),
            Some((vec![[-2000., 2000.], [3000., 2000.]], false))
        );
        assert_eq!(panel.outline.len(), 1, "hovering never adds a corner");
        plan_frame(&ctx, &mut panel, &session, [3000., 2000.], true, &[]);
        let (_, output) = plan_frame(&ctx, &mut panel, &session, [3000., -1000.], false, &[]);
        assert_eq!(filled_quads(&output), 2, "drawn and pending segments");
        plan_frame(&ctx, &mut panel, &session, [3000., -1000.], true, &[]);
        // Enter finishes the open path with every clicked corner.
        plan_frame(
            &ctx,
            &mut panel,
            &session,
            [3000., -1000.],
            false,
            &[egui::Key::Enter],
        );
        assert!(!panel.outline.capturing());
        assert_eq!(
            panel.outline.positions(session.document()).unwrap(),
            vec![[-2000., 2000.], [3000., 2000.], [3000., -1000.]]
        );
        // Left of the drawing direction: the drawn line is the right face.
        panel.justification = Justification::Left;
        panel.stamp.changed();
        let command = panel.request(session.document(), true).unwrap();
        let prepared = command.prepare(&session, actor()).unwrap();
        let native = Compiler::default()
            .compile(prepared.prepared.document(), session.revision())
            .unwrap();
        let shape = &native.snapshot().shapes[&command.feature];
        assert_eq!(shape.solid_count, 1, "one wall, not overlapping pieces");
        let area = 5200. * 200. + 200. * 3000.;
        assert!((shape.volume_mm3 - area * 2500.).abs() < 0.01);
        session.commit(prepared.prepared).unwrap();
        let committed = session.document().clone();
        let wall = model::read_wall(&committed, command.feature).unwrap();
        let ty = model::read_wall_type(&committed, wall.wall_type).unwrap();
        assert_eq!(ty.justification, Justification::Left);
        let plan = model::resolve_wall(&committed, session.parameters(), &wall)
            .unwrap()
            .plan()
            .unwrap();
        assert_eq!(
            plan.outer.points,
            vec![
                [-2000., 2200.],
                [3200., 2200.],
                [3200., -1000.],
                [3000., -1000.],
                [3000., 2000.],
                [-2000., 2000.]
            ],
            "the corner is one miter, with the drawn line as the right face"
        );
        // Undo, Redo, save and reopen keep the path and its alignment.
        session.undo(session.revision(), actor()).unwrap();
        assert!(model::walls(session.document()).next().is_none());
        session.redo(session.revision(), actor()).unwrap();
        assert_eq!(session.document(), &committed);
        let mut bytes = Vec::new();
        multicad_core::project_file::write(
            &multicad_core::project_file::ProjectFile::new(committed.clone()).unwrap(),
            &mut bytes,
            Default::default(),
        )
        .unwrap();
        let reopened = multicad_core::project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &multicad_core::project_file::supported_capabilities(),
        )
        .unwrap()
        .project
        .document;
        assert_eq!(reopened, committed);
        let mut edit = WallPanel::existing(&reopened, command.feature, "Wall path".into()).unwrap();
        assert_eq!(edit.justification, Justification::Left);
        assert!(
            !edit.outline.start_on_empty_click,
            "editing never redraws by accident"
        );
        assert_eq!(
            edit.outline.positions(&reopened).unwrap(),
            vec![[-2000., 2000.], [3000., 2000.], [3000., -1000.]]
        );
        // Editing: continue the path with one more corner, then apply.
        let mut reopened = Session::new(reopened).unwrap();
        edit.sync_source(&reopened);
        edit.outline.continue_drawing();
        plan_frame(&ctx, &mut edit, &reopened, [6000., -1000.], true, &[]);
        plan_frame(
            &ctx,
            &mut edit,
            &reopened,
            [6000., -1000.],
            false,
            &[egui::Key::Enter],
        );
        let command = edit.request(reopened.document(), true).unwrap();
        assert!(command.editing && command.new_types.is_empty());
        assert_eq!(command.wall.justification, Some(Justification::Left));
        let before_edit = reopened.document().clone();
        reopened
            .commit(command.prepare(&reopened, actor()).unwrap().prepared)
            .unwrap();
        let edited = model::read_wall(reopened.document(), command.feature).unwrap();
        assert_eq!(edited.path.len(), 4);
        assert_eq!(edited.path[3], [length(6000.), length(-1000.)]);
        reopened.undo(reopened.revision(), actor()).unwrap();
        assert_eq!(reopened.document(), &before_edit);
    }

    #[test]
    fn invalid_pending_segments_are_refused_and_keep_the_last_valid_path() {
        let session = Session::new(Document::new("Invalid wall path").unwrap()).unwrap();
        let mut panel = WallPanel::new(session.document(), "Wall".into()).unwrap();
        panel.sync_source(&session);
        let ctx = egui::Context::default();
        panel.outline.start_drawing();
        for at in [[0., 0.], [4000., 0.]] {
            plan_frame(&ctx, &mut panel, &session, at, true, &[]);
        }
        let valid = panel.outline.dimensions(session.document()).unwrap();
        // Doubling back along the last segment cannot be built as one wall.
        let (_, output) = plan_frame(&ctx, &mut panel, &session, [2000., 0.], false, &[]);
        let reason = panel.outline.hover_refusal().unwrap().to_string();
        assert!(reason.contains("reverses at point 2"), "{reason}");
        assert!(
            output.shapes.iter().any(|shape| matches!(
                &shape.shape,
                egui::Shape::Text(text) if text.galley.text() == reason
            )),
            "the refusal is shown at the pointer"
        );
        let (changed, _) = plan_frame(&ctx, &mut panel, &session, [2000., 0.], true, &[]);
        assert!(!changed);
        assert_eq!(panel.outline.dimensions(session.document()).unwrap(), valid);
        assert!(
            panel
                .outline
                .message
                .as_deref()
                .unwrap()
                .starts_with("Corner not added")
        );
        // A very sharp return exceeds the miter limit and is refused too.
        panel.outline.ortho = false;
        let (changed, _) = plan_frame(&ctx, &mut panel, &session, [0., 100.], true, &[]);
        assert!(!changed);
        assert!(
            panel
                .outline
                .message
                .as_deref()
                .unwrap()
                .contains("too sharp")
        );
        assert_eq!(panel.outline.dimensions(session.document()).unwrap(), valid);
        // A valid corner is still accepted afterwards.
        let (changed, _) = plan_frame(&ctx, &mut panel, &session, [4000., 3000.], true, &[]);
        assert!(changed);
        assert_eq!(panel.outline.len(), 3);
        // Apply of an invalid path fails without touching the document.
        panel.outline.finish();
        panel
            .outline
            .set_points(&[[0., 0.], [4000., 0.], [1000., 0.]], false);
        let before = session.document().clone();
        let command = panel.request(session.document(), true).unwrap();
        assert!(
            command
                .prepare(&session, Actor::local(Channel::Ui))
                .is_err()
        );
        assert_eq!(session.document(), &before);
    }

    #[test]
    fn escape_backspace_and_short_finishes_leave_no_phantom_corners() {
        let session = Session::new(Document::new("Cancel wall path").unwrap()).unwrap();
        let mut panel = WallPanel::new(session.document(), "Wall".into()).unwrap();
        panel.sync_source(&session);
        let ctx = egui::Context::default();
        let original = panel.outline.dimensions(session.document()).unwrap();
        plan_frame(&ctx, &mut panel, &session, [-3000., 3000.], true, &[]);
        plan_frame(&ctx, &mut panel, &session, [0., 3000.], true, &[]);
        assert_eq!(panel.outline.len(), 2);
        // Backspace removes the last clicked corner; Escape restores the path
        // from before the drawing, with no pending segment left behind.
        plan_frame(
            &ctx,
            &mut panel,
            &session,
            [0., 3000.],
            false,
            &[egui::Key::Backspace],
        );
        assert_eq!(panel.outline.len(), 1);
        plan_frame(
            &ctx,
            &mut panel,
            &session,
            [0., 3000.],
            false,
            &[egui::Key::Escape],
        );
        assert!(!panel.outline.capturing());
        assert_eq!(
            panel.outline.dimensions(session.document()).unwrap(),
            original
        );
        let points = panel.outline.positions(session.document()).unwrap();
        assert_eq!(panel.outline.pending_path(&points), None);
        assert_eq!(
            panel.outline_key(OutlineKey::Cancel),
            None,
            "Esc returns to the form"
        );
        assert_eq!(
            panel.outline_key(OutlineKey::Finish),
            None,
            "Enter returns to Apply"
        );
        // Finishing a single clicked corner keeps the previous path too.
        panel.outline.start_drawing();
        plan_frame(&ctx, &mut panel, &session, [-3000., 3000.], true, &[]);
        assert_eq!(panel.outline_key(OutlineKey::Finish), Some(true));
        assert_eq!(
            panel.outline.dimensions(session.document()).unwrap(),
            original
        );
        assert!(
            panel
                .outline
                .message
                .as_deref()
                .unwrap()
                .contains("at least two corners")
        );
        // Continuing a path never lets Backspace remove its existing corners.
        panel.outline.continue_drawing();
        assert!(!panel.outline.remove_last());
        plan_frame(&ctx, &mut panel, &session, [4000., 3000.], true, &[]);
        assert!(panel.outline.remove_last());
        assert!(!panel.outline.remove_last());
        assert_eq!(
            panel.outline.dimensions(session.document()).unwrap(),
            original
        );
    }

    #[test]
    fn side_terminology_follows_direction_and_reversal_keeps_the_wall_in_place() {
        let session = Session::new(Document::new("Wall sides").unwrap()).unwrap();
        let mut panel = WallPanel::new(session.document(), "Room".into()).unwrap();
        panel.sync_source(&session);
        // A counter-clockwise room: left is inside.
        let room = [[0., 0.], [4000., 0.], [4000., 3000.], [0., 3000.]];
        panel.outline.set_points(&room, true);
        panel.justification = Justification::Left;
        let points = panel.outline.positions(session.document()).unwrap();
        assert_eq!(orientation(&points), Some(true));
        assert_eq!(side_label(Justification::Left, Some(true)), "Left (inside)");
        assert_eq!(
            side_label(Justification::Right, Some(true)),
            "Right (outside)"
        );
        assert_eq!(
            side_label(Justification::Left, Some(false)),
            "Left (outside)"
        );
        assert_eq!(side_label(Justification::Left, None), "Left");
        let sentence = justification_sentence(Justification::Left, Some(true));
        assert!(sentence.contains("right face") && sentence.contains("left is inside"));
        let plan = |panel: &WallPanel| {
            let wall = panel.request(session.document(), true).unwrap().wall;
            let template = model::ResolvedWall {
                tilt_deg: 0.,
                junctions: vec![],
                layers: None,
                points: vec![],
                closed: false,
                base_z_mm: 0.,
                thickness_mm: 200.,
                height_mm: 1.,
                justification: panel.justification,
                openings: vec![],
                cutouts: vec![],
            };
            let points: Vec<_> = wall
                .path
                .iter()
                .map(|[x, y]| {
                    [
                        x.value_in(Unit::Millimeter, None).unwrap(),
                        y.value_in(Unit::Millimeter, None).unwrap(),
                    ]
                })
                .collect();
            let plan = wall_plan(&template, &points, wall.closed).unwrap();
            let mut outer = plan.outer.points.clone();
            outer.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let mut hole = plan.holes[0].points.clone();
            hole.sort_by(|a, b| a.partial_cmp(b).unwrap());
            (outer, hole)
        };
        let before = plan(&panel);
        assert_eq!(
            before.0[0],
            [0., 0.],
            "left of a CCW room: the outline is the outer face"
        );
        assert_eq!(before.1[0], [200., 200.]);
        // Reverse direction through the Inspector control.
        let ctx = egui::Context::default();
        let label = "Reverse direction";
        let find = |output: &egui::FullOutput| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(egui::Rect::from_min_size(text.pos, text.galley.size()).center())
                }
                _ => None,
            })
        };
        let frame = |panel: &mut WallPanel, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(360., 3000.),
                    )),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    panel.show(ui, session.document(), true, PreviewState::Idle);
                },
            );
            output.textures_delta.clear();
            output
        };
        let output = frame(&mut panel, vec![]);
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Text(text) if text.galley.text() == "Left (inside)"
        )));
        let at = find(&output).expect("painted Reverse direction control");
        for pressed in [true, false] {
            frame(
                &mut panel,
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert_eq!(panel.justification, Justification::Right);
        let points = panel.outline.positions(session.document()).unwrap();
        assert_eq!(points[0], [0., 3000.]);
        assert_eq!(orientation(&points), Some(false), "now clockwise");
        assert_eq!(plan(&panel), before, "the wall itself did not move");
        // Openings are placed along the direction, so reversal is refused.
        panel.openings.push(OpeningRow::new(false).unwrap());
        let output = frame(&mut panel, vec![]);
        let at = find(&output).unwrap();
        for pressed in [true, false] {
            frame(
                &mut panel,
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert_eq!(panel.justification, Justification::Right);
        assert_eq!(panel.outline.positions(session.document()).unwrap(), points);
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }
    fn text(text: &str) -> egui::Event {
        egui::Event::Text(text.into())
    }

    #[test]
    fn a_typed_first_wall_point_keeps_exact_coordinates_without_snapping() {
        let session = Session::new(Document::new("Typed wall start").unwrap()).unwrap();
        let mut panel = WallPanel::new(session.document(), "Wall".into()).unwrap();
        panel.sync_source(&session);
        panel.start_new_path();
        let ctx = egui::Context::default();
        let outside = [100_000., 100_000.];
        assert!(
            !plan_input(
                &ctx,
                &mut panel,
                &session,
                outside,
                false,
                vec![text("103;"), key(egui::Key::Enter)]
            )
            .0
        );
        assert!(panel.outline.drawing());
        assert!(
            panel
                .outline
                .positions(session.document())
                .unwrap()
                .is_empty()
        );

        plan_input(
            &ctx,
            &mut panel,
            &session,
            outside,
            false,
            vec![text("-207")],
        );
        assert!(
            plan_frame(
                &ctx,
                &mut panel,
                &session,
                outside,
                false,
                &[egui::Key::Enter]
            )
            .0
        );
        assert_eq!(
            panel.outline.positions(session.document()).unwrap(),
            [[103., -207.]]
        );
        assert!(panel.outline.drawing());
        plan_frame(&ctx, &mut panel, &session, [700., -210.], true, &[]);
        assert_eq!(
            panel.outline.positions(session.document()).unwrap(),
            [[103., -207.], [703., -207.]]
        );
    }

    #[test]
    fn backspace_edits_the_wall_length_without_removing_its_start() {
        let mut session = Session::new(Document::new("Corrected wall length").unwrap()).unwrap();
        let mut panel = WallPanel::new(session.document(), "Wall".into()).unwrap();
        panel.sync_source(&session);
        panel.start_new_path();
        let ctx = egui::Context::default();
        let start = [-2000., 2000.];
        let toward = [-1500., 2100.];
        plan_frame(&ctx, &mut panel, &session, start, true, &[]);
        plan_input(&ctx, &mut panel, &session, toward, false, vec![text("5 m")]);

        let (changed, output) = plan_frame(
            &ctx,
            &mut panel,
            &session,
            toward,
            false,
            &[egui::Key::Backspace],
        );
        assert!(!changed);
        assert_eq!(panel.outline.inline_text(SegmentField::Length), "5 ");
        assert!(panel.outline.drawing());
        assert_eq!(
            panel.outline.positions(session.document()).unwrap(),
            [start]
        );
        assert_eq!(filled_quads(&output), 1);

        plan_input(
            &ctx,
            &mut panel,
            &session,
            toward,
            false,
            vec![key(egui::Key::Backspace), text(".5 m")],
        );
        assert_eq!(panel.outline.inline_text(SegmentField::Length), "5.5 m");
        plan_frame(
            &ctx,
            &mut panel,
            &session,
            toward,
            false,
            &[egui::Key::Enter],
        );
        plan_frame(
            &ctx,
            &mut panel,
            &session,
            toward,
            false,
            &[egui::Key::Enter],
        );
        let command = panel.request(session.document(), true).unwrap();
        session
            .commit(
                command
                    .prepare(&session, Actor::local(Channel::Ui))
                    .unwrap()
                    .prepared,
            )
            .unwrap();
        let wall = model::read_wall(session.document(), command.feature).unwrap();
        assert_eq!(
            wall.path,
            [
                [length(-2000.), length(2000.)],
                [length(3500.), length(2000.)]
            ]
        );
    }

    #[test]
    fn a_four_by_three_metre_room_is_typed_as_four_lengths_and_closes_exactly() {
        let session = Session::new(Document::new("Typed room").unwrap()).unwrap();
        let mut panel = WallPanel::new(session.document(), "Room".into()).unwrap();
        panel.sync_source(&session);
        let ctx = egui::Context::default();
        // The first click (on empty plan space) sets where the wall starts.
        plan_frame(&ctx, &mut panel, &session, [-2000., 2000.], true, &[]);
        assert!(panel.outline.drawing());
        assert_eq!(panel.outline.len(), 1);
        // Typing a number enters Length; the fields stand beside the segment.
        let (_, _) = plan_input(
            &ctx,
            &mut panel,
            &session,
            [-1500., 2100.],
            false,
            vec![text("4 m")],
        );
        assert_eq!(panel.outline.inline_text(SegmentField::Length), "4 m");
        assert!(panel.outline.inline_fields_visible());
        // Before Enter the pending segment already shows the typed length,
        // its direction snapped to +X toward the pointer.
        let (_, output) = plan_frame(&ctx, &mut panel, &session, [-1500., 2100.], false, &[]);
        let points = panel.outline.positions(session.document()).unwrap();
        assert_eq!(
            panel.outline.pending_path(&points),
            Some((vec![[-2000., 2000.], [2000., 2000.]], false))
        );
        assert_eq!(filled_quads(&output), 1, "the typed segment is previewed");
        assert!(panel.outline.inline_input_active());
        plan_input(
            &ctx,
            &mut panel,
            &session,
            [-1500., 2100.],
            false,
            vec![key(egui::Key::Enter)],
        );
        assert_eq!(
            panel.outline.positions(session.document()).unwrap(),
            vec![[-2000., 2000.], [2000., 2000.]]
        );
        assert!(
            panel.outline.drawing(),
            "the chain continues from the new end"
        );
        assert_eq!(panel.outline.inline_text(SegmentField::Length), "");
        // Length keeps focus for the next segment: centimetres, toward +Y.
        plan_input(
            &ctx,
            &mut panel,
            &session,
            [2100., 2600.],
            false,
            vec![text("300cm")],
        );
        plan_input(
            &ctx,
            &mut panel,
            &session,
            [2100., 2600.],
            false,
            vec![key(egui::Key::Enter)],
        );
        // Tab moves to Angle for an exact direction regardless of the pointer.
        plan_input(
            &ctx,
            &mut panel,
            &session,
            [5000., 0.],
            false,
            vec![text("4 m")],
        );
        plan_input(
            &ctx,
            &mut panel,
            &session,
            [5000., 0.],
            false,
            vec![key(egui::Key::Tab)],
        );
        plan_input(
            &ctx,
            &mut panel,
            &session,
            [5000., 0.],
            false,
            vec![text("180")],
        );
        assert_eq!(panel.outline.inline_text(SegmentField::Angle), "180");
        plan_input(
            &ctx,
            &mut panel,
            &session,
            [5000., 0.],
            false,
            vec![key(egui::Key::Enter)],
        );
        plan_input(
            &ctx,
            &mut panel,
            &session,
            [5000., 0.],
            false,
            vec![text("3000")],
        );
        plan_input(
            &ctx,
            &mut panel,
            &session,
            [5000., 0.],
            false,
            vec![key(egui::Key::Tab)],
        );
        plan_input(
            &ctx,
            &mut panel,
            &session,
            [5000., 0.],
            false,
            vec![text("270")],
        );
        plan_input(
            &ctx,
            &mut panel,
            &session,
            [5000., 0.],
            false,
            vec![key(egui::Key::Enter)],
        );
        // The fourth length lands exactly on the start, which closes the room.
        assert!(panel.outline.closed());
        assert!(!panel.outline.capturing());
        assert_eq!(
            panel.outline.positions(session.document()).unwrap(),
            vec![
                [-2000., 2000.],
                [2000., 2000.],
                [2000., 5000.],
                [-2000., 5000.]
            ]
        );
        let command = panel.request(session.document(), true).unwrap();
        assert!(command.wall.closed);
        let prepared = command
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        let model = Compiler::default()
            .compile(prepared.prepared.document(), session.revision())
            .unwrap();
        let shape = &model.snapshot().shapes[&prepared.outputs[0].feature];
        assert_eq!(shape.solid_count, 1, "one connected, mitered room");
        assert!(
            (shape.volume_mm3 - 14000. * 200. * 2500.).abs() < 1e-3,
            "{}",
            shape.volume_mm3
        );
    }

    #[test]
    fn invalid_inline_entries_are_refused_and_a_click_places_the_typed_corner() {
        let session = Session::new(Document::new("Typed wall").unwrap()).unwrap();
        let mut panel = WallPanel::new(session.document(), "Wall".into()).unwrap();
        panel.sync_source(&session);
        let ctx = egui::Context::default();
        plan_frame(&ctx, &mut panel, &session, [-2000., 2000.], true, &[]);
        for bad in ["-2 m", "3 yards", "0"] {
            plan_frame(&ctx, &mut panel, &session, [0., 2100.], false, &[]);
            panel.outline.set_inline_text(SegmentField::Length, bad);
            panel.outline.request_inline_commit();
            let (changed, _) = plan_frame(&ctx, &mut panel, &session, [0., 2100.], false, &[]);
            assert!(!changed, "{bad}");
            assert_eq!(panel.outline.len(), 1, "{bad}");
            assert!(
                panel
                    .outline
                    .message
                    .as_deref()
                    .unwrap()
                    .starts_with("Corner not added"),
                "{bad}"
            );
        }
        panel.outline.set_inline_text(SegmentField::Length, "");
        panel.outline.set_inline_text(SegmentField::Angle, "north");
        panel.outline.request_inline_commit();
        plan_frame(&ctx, &mut panel, &session, [0., 2100.], false, &[]);
        assert_eq!(panel.outline.len(), 1);
        // A valid length with the pointer below: the direction snaps to -Y,
        // and a click places the shown, exact corner.
        panel.outline.set_inline_text(SegmentField::Angle, "");
        panel.outline.set_inline_text(SegmentField::Length, "3.5 m");
        plan_frame(&ctx, &mut panel, &session, [-1900., -400.], true, &[]);
        assert_eq!(
            panel.outline.positions(session.document()).unwrap(),
            vec![[-2000., 2000.], [-2000., -1500.]]
        );
        assert_eq!(panel.outline.inline_text(SegmentField::Length), "");
        // Without entered values a click places the snapped pointer as before.
        plan_frame(&ctx, &mut panel, &session, [1000., -1500.], true, &[]);
        assert_eq!(
            panel.outline.positions(session.document()).unwrap(),
            vec![[-2000., 2000.], [-2000., -1500.], [1000., -1500.]]
        );
    }
}

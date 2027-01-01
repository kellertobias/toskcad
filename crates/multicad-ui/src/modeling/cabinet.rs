//! Cabinet inspector: build or edit a parametric carcass from an envelope, or
//! place a rectangular panel from panel stock with grain, banding and
//! oversize. Panel stock is defined in Project → Materials.
use super::{
    FormStamp, PreviewState,
    cabinet_edit::{self, CabinetGuide},
    diagram::{self, Choice, DiagramLink, Key},
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
};
mod fields;
#[cfg(test)]
mod naming_tests;
mod placement;
#[cfg(test)]
mod placement_tests;
mod points;
mod viewport;
mod visual;
#[cfg(test)]
mod visual_tests;
use crate::{controls, egui};
use fields::CabinetFields;
use multicad_core::{
    commands::{Actor, Session},
    constraint_sketch::Dimension,
    document::{Document, EntityId},
    materials::{self, LibraryDefinition, StockKind},
    model::{
        self, Back, Band, BodyOutput, CarcassDefinition, CarcassRequest, Construction, GrainAxis,
        ModelPrepared, PanelDefinition, PanelEdges, PanelPlane, PanelRequest, PanelSource,
        ProfileSource, RigidPose, ShelfLayout, Shelves, angle, length,
    },
};
pub(in crate::modeling) use points::PanelPointPick;

/// The typed intent sent to native preview and Apply.
#[derive(Clone, Debug)]
pub enum CabinetCommand {
    Carcass {
        existing: Option<EntityId>,
        request: Box<CarcassRequest>,
    },
    Panel {
        editing: bool,
        feature: EntityId,
        name: String,
        panel: Box<PanelDefinition>,
        /// CAD-430: a position/orientation typed or picked in the
        /// inspector, applied with the panel edit in one step.
        placement: Option<Box<model::PanelPlacementRequest>>,
        /// A new panel's viewport placement and its reserved Move / rotate feature.
        draft_pose: Option<(Box<PanelDraftPose>, EntityId)>,
    },
}
#[derive(Clone, Debug)]
pub enum PanelDraftPose {
    Rectangle([[f64; 3]; 2]),
    Outline(RigidPose),
}

impl CabinetCommand {
    pub(super) fn prepare(&self, session: &Session, actor: Actor) -> Result<ModelPrepared, String> {
        let revision = session.revision();
        match self {
            Self::Carcass {
                existing: Some(id),
                request,
            } => model::prepare_carcass_edit(session, revision, actor, *id, &request.definition)
                .map(|p| p.model),
            Self::Carcass {
                existing: None,
                request,
            } => model::prepare_carcass(session, revision, actor, request).map(|p| p.model),
            Self::Panel {
                editing: true,
                feature,
                panel,
                placement: Some(placement),
                ..
            } => {
                model::prepare_panel_placement(session, revision, actor, *feature, panel, placement)
            }
            Self::Panel {
                editing: true,
                feature,
                panel,
                ..
            } => model::prepare_panel_edit(session, revision, actor, *feature, panel),
            Self::Panel {
                editing: false,
                feature,
                name,
                panel,
                draft_pose,
                ..
            } => {
                let request = PanelRequest {
                    feature: *feature,
                    body: panel.output.body,
                    name: name.clone(),
                    panel: (**panel).clone(),
                };
                match draft_pose
                    .as_ref()
                    .map(|(pose, feature)| (&**pose, *feature))
                {
                    Some((PanelDraftPose::Outline(pose), placement_feature)) => {
                        model::prepare_panel_with_profile_pose(
                            session,
                            revision,
                            actor,
                            &request,
                            *pose,
                            placement_feature,
                        )
                    }
                    Some((PanelDraftPose::Rectangle(basis), placement_feature)) => {
                        model::prepare_panel_with_orientation(
                            session,
                            revision,
                            actor,
                            &request,
                            *basis,
                            placement_feature,
                        )
                    }
                    None => model::prepare_panel(session, revision, actor, &request),
                }
            }
        }
        .map_err(|e| e.to_string())
    }
    /// Panel edits keep their feature; carcass edits add or remove panels and
    /// run as source changes like levels.
    pub fn edit_id(&self) -> Option<EntityId> {
        match self {
            Self::Panel {
                editing: true,
                feature,
                ..
            } => Some(*feature),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Carcass,
    Panel,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackKind {
    None,
    Inset,
    Overlay,
}

fn field(value: f64, unit: &'static str) -> DimensionField {
    let d = if unit == "deg" {
        angle(value)
    } else {
        length(value)
    };
    DimensionField::from_dimension(&d, unit).expect("literal field")
}
fn of(d: &Dimension, unit: &'static str) -> Result<DimensionField, String> {
    DimensionField::from_dimension(d, unit)
}
/// The generated name prefix for a panel cut from `stock`: the stock's own
/// display name, its material name when the stock still has the editor's
/// placeholder name, or `Panel` without stock.
fn panel_name_prefix(document: &Document, stock: Option<EntityId>) -> Option<String> {
    let entity = document.get(stock?)?;
    let name = entity.name.trim();
    if !name.is_empty() && !crate::materials::is_default_panel_stock_name(name) {
        return Some(name.to_owned());
    }
    match materials::read(entity).ok().flatten() {
        Some(LibraryDefinition::Stock(s)) => document
            .get(s.material)
            .map(|material| material.name.trim().to_owned())
            .filter(|name| !name.is_empty()),
        _ => None,
    }
}

/// `MPX 6 - 1`, `MPX 6 - 2`, … skipping names any entity already uses,
/// including the producer feature label; `Panel 1` without a stock name.
pub(super) fn generated_panel_name(document: &Document, stock: Option<EntityId>) -> String {
    let mut names = super::names::GeneratedNames::new(document);
    match panel_name_prefix(document, stock) {
        Some(prefix) => names.numbered_with(&prefix, " - ", " feature"),
        None => names.numbered("Panel", " feature"),
    }
}

/// Panel stock entries: (stock, name, thickness).
pub(super) fn panel_stocks(document: &Document) -> Vec<(EntityId, String, f64)> {
    document
        .entities()
        .filter_map(|e| match materials::read(e).ok().flatten() {
            Some(LibraryDefinition::Stock(s)) => match s.specification {
                StockKind::Panel { thickness_mm, .. } => Some((e.id, e.name.clone(), thickness_mm)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}
pub(super) fn stock_combo(
    ui: &mut egui::Ui,
    id: &str,
    stocks: &[(EntityId, String, f64)],
    value: &mut Option<EntityId>,
    allow_create: bool,
) -> (bool, bool) {
    let selected = value
        .and_then(|v| stocks.iter().find(|(s, ..)| *s == v))
        .map_or_else(
            || crate::localization::text("Choose panel stock").into(),
            |(_, n, t)| format!("{n} · {t} mm"),
        );
    let mut changed = false;
    let create = controls::inspector_combo(ui, id)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (s, n, t) in stocks {
                changed |= ui
                    .selectable_value(value, Some(*s), format!("{n} · {t} mm"))
                    .changed();
            }
            allow_create
                && ui
                    .button(crate::materials::ToolStock::Panel.label())
                    .clicked()
        })
        .inner
        .unwrap_or(false);
    (changed, create)
}

pub(super) struct CabinetPanel {
    stamp: FormStamp,
    kind: Kind,
    /// The carcass or panel feature being edited.
    existing: Option<EntityId>,
    feature: EntityId,
    body: EntityId,
    name: String,
    stock: Option<EntityId>,
    origin: [DimensionField; 3],
    // Carcass
    rotation: DimensionField,
    width: DimensionField,
    height: DimensionField,
    depth: DimensionField,
    construction: Construction,
    upper_rail: bool,
    rail_height: DimensionField,
    back: BackKind,
    back_stock: Option<EntityId>,
    recess: DimensionField,
    offsets: bool,
    shelf_count: u32,
    shelf_offsets: String,
    setback: DimensionField,
    clearance: DimensionField,
    options: Option<CabinetFields>,
    shelf_drag: Option<(cabinet_edit::ShelfHandle, egui::Pos2)>,
    group: bool,
    // Both: front band on carcasses, chosen edges on panels.
    banded: bool,
    band: DimensionField,
    allowance: DimensionField,
    // Panel
    plane: PanelPlane,
    profile: Option<ProfileSource>,
    profile_preview: Option<super::flat_panel::FlatPanelGuide>,
    profile_placement: Option<RigidPose>,
    length: DimensionField,
    panel_width: DimensionField,
    grain: GrainAxis,
    edges: [bool; 4],
    saved_panel_edges: PanelEdges,
    oversize: DimensionField,
    /// Where an existing panel is (CAD-430); None while creating.
    placement: Option<placement::PlacementFields>,
    placement_only: bool,
    error: Option<String>,
    /// Display-only envelope guide for (stamp, source revision).
    guide: Option<(FormStamp, u64, Option<CabinetGuide>)>,
    link: DiagramLink,
    // Panel viewport draft (CAD-374).
    resize: super::primitive::gizmo::ResizeGizmo,
    pose: super::primitive::pose::PoseGizmo,
    draft_basis: Option<[[f64; 3]; 2]>,
    placement_feature: EntityId,
    corner_inputs: super::primitive::corner_inputs::CornerInputs,
    last_shape: Option<model::ResolvedPrimitive>,
    // Point-to-point placement of the panel draft (CAD-375).
    point_pick: Option<points::PanelPointPick>,
    alignment: Option<points::PanelAlignment>,
    /// The name was generated from the stock and follows stock changes until
    /// the user types their own (CAD-377).
    name_generated: bool,
}
impl CabinetPanel {
    pub fn new(document: &Document, name: String) -> Self {
        let stocks = panel_stocks(document);
        let thinnest = stocks
            .iter()
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|s| s.0);
        let thickest = stocks
            .iter()
            .max_by(|a, b| a.2.total_cmp(&b.2))
            .map(|s| s.0);
        Self {
            stamp: FormStamp::new(),
            kind: Kind::Carcass,
            existing: None,
            feature: EntityId::new(),
            body: EntityId::new(),
            name,
            stock: thickest,
            origin: [field(0., "mm"), field(0., "mm"), field(0., "mm")],
            rotation: field(0., "deg"),
            width: field(600., "mm"),
            height: field(720., "mm"),
            depth: field(560., "mm"),
            construction: Construction::SidesFullHeight,
            upper_rail: true,
            rail_height: field(160., "mm"),
            back: if thinnest.is_some() && thinnest != thickest {
                BackKind::Inset
            } else {
                BackKind::None
            },
            back_stock: thinnest,
            recess: field(10., "mm"),
            offsets: false,
            shelf_count: 1,
            shelf_offsets: "250, 450".into(),
            setback: field(20., "mm"),
            clearance: field(1., "mm"),
            options: None,
            shelf_drag: None,
            group: true,
            banded: true,
            band: field(2., "mm"),
            allowance: field(0., "mm"),
            plane: PanelPlane::Xy,
            profile: None,
            profile_preview: None,
            profile_placement: None,
            length: field(800., "mm"),
            panel_width: field(400., "mm"),
            // New panels default to Grain: Any (CAD-365); reopening keeps
            // the saved choice.
            grain: GrainAxis::Free,
            edges: [false; 4],
            saved_panel_edges: PanelEdges::default(),
            oversize: field(0., "mm"),
            placement: None,
            placement_only: false,
            error: None,
            guide: None,
            link: DiagramLink::default(),
            resize: super::primitive::gizmo::ResizeGizmo::locked(viewport::LOCKED),
            pose: Default::default(),
            draft_basis: None,
            placement_feature: EntityId::new(),
            corner_inputs: Default::default(),
            last_shape: None,
            point_pick: None,
            alignment: None,
            name_generated: false,
        }
    }
    pub fn cabinet(document: &Document, name: String) -> Self {
        let mut form = Self::new(document, name);
        let thickness = panel_stocks(document)
            .iter()
            .find(|(id, ..)| Some(*id) == form.stock)
            .map_or(18., |(_, _, t)| *t);
        form.options = Some(CabinetFields::new(form.stock, thickness));
        form
    }
    pub fn panel(document: &Document, name: String) -> Self {
        let mut form = Self::new(document, name);
        form.kind = Kind::Panel;
        form
    }
    /// A new panel named from its selected stock (CAD-377).
    pub fn generated_panel(document: &Document) -> Self {
        let mut form = Self::panel(document, String::new());
        form.name_generated = true;
        form.name = generated_panel_name(document, form.stock);
        form
    }
    pub(super) fn set_profile(&mut self, draft: super::FlatPanelProfile) {
        let (source, guide) = draft.into_parts();
        self.profile = Some(source);
        self.profile_preview = Some(guide);
        self.banded = false;
        self.stamp.changed();
    }
    pub(super) fn select_stock(&mut self, id: EntityId, document: &Document) {
        self.stock = Some(id);
        self.stock_changed(document);
        self.stamp.changed();
        self.error = None;
        self.guide = None;
    }
    /// A generated name follows the newly chosen stock; a typed name stays.
    fn stock_changed(&mut self, document: &Document) {
        if let Some(fields) = &mut self.options
            && fields.stock.is_none()
        {
            fields.stock = self.stock;
        }
        if self.name_generated && self.kind == Kind::Panel && self.existing.is_none() {
            self.name = generated_panel_name(document, self.stock);
        }
    }
    /// Viewport dimensions of the carcass being drafted, planned exactly as
    /// Apply would plan it; `None` for panels or an invalid draft.
    pub fn guide(&mut self, document: &Document, revision: u64) -> Option<&CabinetGuide> {
        if self
            .guide
            .as_ref()
            .is_none_or(|(stamp, rev, _)| *stamp != self.stamp || *rev != revision)
        {
            let guide = match self.request(document, true) {
                Ok(CabinetCommand::Carcass { request, .. }) => {
                    cabinet_edit::carcass_guide(document, &request.definition).ok()
                }
                _ => None,
            };
            self.guide = Some((self.stamp, revision, guide));
        }
        let guide = self.guide.as_mut()?.2.as_mut()?;
        guide.selected_bay = self.options.as_ref().and_then(|o| o.selected_bay);
        Some(guide)
    }
    pub(super) fn drag_shelf(
        &mut self,
        response: &egui::Response,
        camera: crate::camera::Camera,
        session: &Session,
    ) -> bool {
        let Some(guide) = self.guide(session.document(), session.revision()) else {
            return false;
        };
        let hover = response
            .hover_pos()
            .and_then(|pos| guide.shelf_at(camera, response.rect, pos));
        let primary = egui::PointerButton::Primary;
        if hover.is_none()
            && let Some(key) = response
                .hover_pos()
                .and_then(|pos| guide.opening_at(camera, response.rect, pos))
        {
            response.ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            if response.clicked_by(primary)
                && let Some(options) = &mut self.options
            {
                options.select_opening(key);
                response.ctx.request_repaint();
            }
        }
        if response.ctx.input(|i| i.pointer.button_pressed(primary)) {
            self.shelf_drag = hover.zip(response.hover_pos());
        }
        let dragging = response.dragged_by(primary) || response.drag_stopped_by(primary);
        let drag = self.shelf_drag;
        if !response.ctx.input(|i| i.pointer.primary_down()) {
            self.shelf_drag = None;
        }
        if hover.is_some() || drag.is_some() {
            response
                .ctx
                .set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        let (Some((handle, press)), Some(pos)) = (drag, response.interact_pointer_pos()) else {
            return false;
        };
        if !dragging {
            return false;
        }
        let delta = f64::from((press.y - pos.y) / camera.scale);
        match self.move_shelf(session, handle, delta) {
            Ok(changed) => changed,
            Err(error) => {
                egui::Tooltip::always_open(
                    response.ctx.clone(),
                    response.layer_id,
                    response.id.with("shelf-error"),
                    pos,
                )
                .show(|ui| {
                    ui.label(error);
                });
                false
            }
        }
    }

    fn move_shelf(
        &mut self,
        session: &Session,
        handle: cabinet_edit::ShelfHandle,
        delta: f64,
    ) -> Result<bool, String> {
        let Some(current) = &self.options else {
            return Ok(false);
        };
        let mut next = current.clone();
        if !next.move_shelf(session.document(), handle, delta)? {
            return Ok(false);
        }
        let original = self.options.replace(next);
        let checked = self.request(session.document(), true).and_then(|command| {
            let CabinetCommand::Carcass { request, .. } = command else {
                return Err("Select a cabinet".into());
            };
            cabinet_edit::carcass_guide(session.document(), &request.definition)
        });
        match checked {
            Ok(guide) => {
                self.stamp.changed();
                self.error = None;
                self.guide = Some((self.stamp, session.revision(), Some(guide)));
                Ok(true)
            }
            Err(error) => {
                self.options = original;
                Err(error)
            }
        }
    }
    /// Open an applied panel: a carcass panel opens its carcass.
    pub fn existing(document: &Document, feature: EntityId) -> Result<Self, String> {
        let panel = model::read_panel(document, feature).map_err(|e| e.to_string())?;
        let name = |id| document.get(id).map(|e| e.name.clone()).unwrap_or_default();
        let mut form = Self::new(document, String::new());
        match &panel.source {
            PanelSource::Carcass { carcass, .. } => {
                let c = model::read_carcass(document, *carcass).map_err(|e| e.to_string())?;
                form.kind = Kind::Carcass;
                form.existing = Some(*carcass);
                form.name = name(*carcass);
                form.stock = Some(c.stock);
                form.options = c.cabinet.as_ref().map(CabinetFields::of).transpose()?;
                form.origin = [
                    of(&c.origin[0], "mm")?,
                    of(&c.origin[1], "mm")?,
                    of(&c.origin[2], "mm")?,
                ];
                form.rotation = of(&c.rotation, "deg")?;
                form.width = of(&c.width, "mm")?;
                form.height = of(&c.height, "mm")?;
                form.depth = of(&c.depth, "mm")?;
                form.construction = c.construction;
                if c.construction == Construction::OpenTop {
                    let rail = c
                        .cabinet
                        .as_ref()
                        .and_then(|cfg| cfg.upper_rail_height.as_ref());
                    form.upper_rail = rail.is_some();
                    if let Some(height) = rail {
                        form.rail_height = of(height, "mm")?;
                    }
                }
                (form.back, form.back_stock) = match &c.back {
                    Back::None => (BackKind::None, form.back_stock),
                    Back::Inset { stock, recess } => {
                        form.recess = of(recess, "mm")?;
                        (BackKind::Inset, Some(*stock))
                    }
                    Back::Overlay { stock } => (BackKind::Overlay, Some(*stock)),
                };
                match &c.shelves.layout {
                    ShelfLayout::Even { count } => {
                        form.offsets = false;
                        form.shelf_count = *count;
                    }
                    ShelfLayout::Offsets { offsets } => {
                        form.offsets = true;
                        form.shelf_offsets = offsets
                            .iter()
                            .map(|d| match d {
                                Dimension::Literal { value, .. } => value.to_string(),
                                Dimension::Expression { expression } => expression.text.clone(),
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                    }
                }
                form.setback = of(&c.shelves.setback, "mm")?;
                form.clearance = of(&c.shelves.clearance, "mm")?;
                form.group = c.group.is_some();
                form.banded = c.front_band.is_some();
                if let Some(b) = &c.front_band {
                    form.band = of(&b.thickness, "mm")?;
                    form.allowance = of(b.allowance.as_ref().unwrap_or(&length(0.)), "mm")?;
                }
            }
            PanelSource::Rectangle {
                stock,
                plane,
                origin,
                length: l,
                width: w,
            } => {
                form.kind = Kind::Panel;
                form.existing = Some(feature);
                form.feature = feature;
                form.body = panel.output.body;
                form.name = name(panel.output.body);
                form.stock = Some(*stock);
                form.plane = *plane;
                form.origin = [
                    of(&origin[0], "mm")?,
                    of(&origin[1], "mm")?,
                    of(&origin[2], "mm")?,
                ];
                form.length = of(l, "mm")?;
                form.panel_width = of(w, "mm")?;
                form.grain = panel.grain;
                let bands = panel.edges.bands();
                form.edges = bands.map(|b| b.is_some());
                form.banded = bands.iter().any(Option::is_some);
                if let Some(b) = bands.into_iter().flatten().next() {
                    form.band = of(&b.thickness, "mm")?;
                    form.allowance = of(b.allowance.as_ref().unwrap_or(&length(0.)), "mm")?;
                }
                form.saved_panel_edges = panel.edges.clone();
                if let Some(o) = &panel.oversize {
                    form.oversize = of(o, "mm")?;
                }
                form.placement =
                    placement::PlacementFields::open(document, panel.output.body, feature);
            }
            PanelSource::WoodBox { .. } => {
                return Err("Open the Wood Box recipe to edit this generated face".into());
            }
            PanelSource::Profile { stock, profile } => {
                form.kind = Kind::Panel;
                form.existing = Some(feature);
                form.feature = feature;
                form.body = panel.output.body;
                form.name = name(panel.output.body);
                form.stock = Some(*stock);
                form.profile = Some(profile.clone());
                form.grain = panel.grain;
                form.banded = false;
                if let Some(oversize) = &panel.oversize {
                    form.oversize = of(oversize, "mm")?;
                }
            }
        }
        Ok(form)
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    /// The panel body this draft creates or edits.
    pub(in crate::modeling) fn body(&self) -> EntityId {
        self.body
    }
    pub(super) fn panel_body(&self) -> Option<EntityId> {
        (self.kind == Kind::Panel).then_some(self.body)
    }
    pub(super) fn limit_to_placement(&mut self) {
        self.placement_only = self.placement.is_some();
    }
    pub fn label(&self) -> &'static str {
        match self.kind {
            Kind::Carcass if self.options.is_some() => "Cabinet",
            Kind::Carcass => "Carcass",
            Kind::Panel if self.placement_only => "Move or rotate panel",
            Kind::Panel => "Panel",
        }
    }
    fn band(&self, document: &Document) -> Result<Band, String> {
        Ok(Band {
            thickness: self.band.resolve(document)?,
            allowance: Some(self.allowance.resolve(document)?),
        })
    }
    pub fn request(&self, document: &Document, enabled: bool) -> Result<CabinetCommand, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 1000 {
            return Err("Enter a name with 1–1000 bytes".into());
        }
        let stock = self.stock.ok_or("Choose or create panel stock")?;
        match self.kind {
            Kind::Carcass => {
                let [x, y, z] = &self.origin;
                let origin = [
                    x.resolve(document)?,
                    y.resolve(document)?,
                    z.resolve(document)?,
                ];
                let back_stock = || self.back_stock.ok_or("Choose the back panel stock");
                let layout = if self.options.is_some() {
                    ShelfLayout::Even { count: 0 }
                } else if self.offsets {
                    ShelfLayout::Offsets {
                        offsets: self
                            .shelf_offsets
                            .split(',')
                            .filter(|s| !s.trim().is_empty())
                            .map(|s| {
                                s.trim().parse::<f64>().map(length).map_err(|_| {
                                    format!("Shelf offset \"{}\" is not a number", s.trim())
                                })
                            })
                            .collect::<Result<_, _>>()?,
                    }
                } else {
                    ShelfLayout::Even {
                        count: self.shelf_count,
                    }
                };
                let mut cabinet = self
                    .options
                    .as_ref()
                    .map(|o| o.spec(document))
                    .transpose()?;
                if self.construction == Construction::OpenTop
                    && self.upper_rail
                    && let Some(c) = &mut cabinet
                {
                    c.upper_rail_height = Some(self.rail_height.resolve(document)?);
                }
                let definition = CarcassDefinition {
                    cabinet,
                    origin,
                    rotation: self.rotation.resolve(document)?,
                    width: self.width.resolve(document)?,
                    height: self.height.resolve(document)?,
                    depth: self.depth.resolve(document)?,
                    stock,
                    construction: self.construction,
                    back: match self.back {
                        BackKind::None => Back::None,
                        BackKind::Inset => Back::Inset {
                            stock: back_stock()?,
                            recess: self.recess.resolve(document)?,
                        },
                        BackKind::Overlay => Back::Overlay {
                            stock: back_stock()?,
                        },
                    },
                    shelves: Shelves {
                        layout,
                        setback: self.setback.resolve(document)?,
                        clearance: self.clearance.resolve(document)?,
                    },
                    front_band: self.banded.then(|| self.band(document)).transpose()?,
                    group: None,
                };
                Ok(CabinetCommand::Carcass {
                    existing: self.existing,
                    request: Box::new(CarcassRequest {
                        carcass: self.feature,
                        name: self.name.clone(),
                        definition,
                        group: self.group,
                    }),
                })
            }
            Kind::Panel => {
                let placement = match &self.placement {
                    Some(fields) => fields.request(document)?.map(Box::new),
                    None => None,
                };
                if self.placement_only {
                    let panel = model::read_panel(document, self.feature)
                        .map_err(|error| error.to_string())?;
                    return Ok(CabinetCommand::Panel {
                        placement,
                        draft_pose: None,
                        editing: true,
                        feature: self.feature,
                        name: self.name.clone(),
                        panel: Box::new(panel),
                    });
                }
                let source = if let Some(profile) = &self.profile {
                    PanelSource::Profile {
                        stock,
                        profile: profile.clone(),
                    }
                } else {
                    super::flat_panel::FlatPanelRectangle::resolve(
                        document,
                        self.plane,
                        &self.origin,
                        &self.length,
                        &self.panel_width,
                    )?
                    .panel(stock)
                };
                let band = self.banded.then(|| self.band(document)).transpose()?;
                let saved = self.saved_panel_edges.bands();
                let shared_changed = band
                    .as_ref()
                    .zip(saved.into_iter().flatten().next())
                    .is_some_and(|(band, first_saved)| {
                        band.thickness != first_saved.thickness
                            || band.allowance.as_ref()
                                != Some(first_saved.allowance.as_ref().unwrap_or(&length(0.)))
                    });
                let pick = |i: usize| {
                    let band = band.as_ref().filter(|_| self.edges[i])?;
                    // The shared fields show the first saved strip. Changing only
                    // edge selection keeps the original strip on each other edge.
                    if !shared_changed && let Some(original) = saved[i] {
                        return Some(original.clone());
                    }
                    Some(band.clone())
                };
                let oversize = self.oversize.resolve(document)?;
                let zero = matches!(oversize, Dimension::Literal { value, .. } if value == 0.);
                Ok(CabinetCommand::Panel {
                    placement,
                    draft_pose: self
                        .profile_placement
                        .map(PanelDraftPose::Outline)
                        .or_else(|| self.draft_basis.map(PanelDraftPose::Rectangle))
                        .map(|pose| (Box::new(pose), self.placement_feature)),
                    editing: self.existing.is_some(),
                    feature: self.feature,
                    name: self.name.clone(),
                    panel: Box::new(PanelDefinition {
                        output: BodyOutput { body: self.body },
                        source,
                        grain: self.grain,
                        edges: PanelEdges {
                            u_start: pick(0),
                            u_end: pick(1),
                            v_start: pick(2),
                            v_end: pick(3),
                        },
                        oversize: (!zero).then_some(oversize),
                    }),
                })
            }
        }
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        let mut changed = false;
        match self.kind {
            Kind::Panel if self.placement_only => controls::inspector_form(ui, self.label()),
            Kind::Panel => {
                controls::inspector_form(ui, self.label());
                if self.profile.is_some() {
                    controls::form_intro(ui, "Stock and outline", None);
                } else {
                    controls::form_intro(
                        ui,
                        "Stock and size",
                        Some(
                            "Drag a blue corner to resize or click it to enter dimensions. Use the arrows and rings to place a new panel.",
                        ),
                    );
                }
                controls::form_instruction(ui, "Panel stock sets the thickness.");
                if self.existing.is_none() {
                    changed |= self.show_name(ui);
                }
            }
            Kind::Carcass => {
                controls::inspector_layout(ui);
                crate::controls::inspector_tool_label(ui, self.label());
                ui.small(if self.existing.is_some() {
                    "Edit the carcass. Panels whose role remains keep their Parts; shelves and backs are added or removed."
                } else {
                    "Sides, top, bottom, back and shelves from an outside envelope. Each panel is a named Part you can select."
                });
                self.show_role_changes(ui, document, enabled);
                changed |= self.show_name(ui);
            }
        }
        if self.placement_only {
            changed |= self.show_panel_placement(ui, document);
        } else {
            let stocks = panel_stocks(document);
            ui.label(crate::localization::text(match self.kind {
                Kind::Carcass if self.options.is_some() => "Main body material / stock",
                Kind::Carcass => "Carcass stock",
                Kind::Panel => "Panel stock",
            }));
            let stock_kind = crate::materials::ToolStock::Panel;
            let (selected, create) = if stocks.is_empty() {
                (false, stock_kind.show_empty_state(ui))
            } else {
                stock_combo(ui, "cabinet-stock", &stocks, &mut self.stock, true)
            };
            if create {
                return Some(ModelEvent::CreateStock(stock_kind));
            }
            if selected {
                self.stock_changed(document);
            }
            changed |= selected;
            match self.kind {
                Kind::Carcass => {
                    ui.separator();
                    changed |= self.show_carcass(ui, document, &stocks);
                }
                Kind::Panel => changed |= self.show_panel(ui, document),
            }
        }
        ui.separator();
        if self.kind == Kind::Carcass {
            ui.small(crate::localization::text(
                "The viewport shows the envelope dimensions and shelf heights of this draft.",
            ));
        }
        form::preview_status(ui, self.stamp, preview);
        let validation = self.request(document, enabled);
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
            Some(FormAction::Preview) => match self.request(document, enabled) {
                Ok(request) => Some(ModelEvent::Preview {
                    stamp: self.stamp,
                    request: ModelRequest::Cabinet(Box::new(request)),
                }),
                Err(error) => {
                    self.error = Some(error);
                    None
                }
            },
            Some(FormAction::Apply)
                if preview.ready(self.stamp) && self.request(document, enabled).is_ok() =>
            {
                Some(ModelEvent::Apply)
            }
            _ => None,
        }
    }
    fn show_role_changes(&self, ui: &mut egui::Ui, document: &Document, enabled: bool) {
        let (Some(carcass), Ok(CabinetCommand::Carcass { request, .. })) =
            (self.existing, self.request(document, enabled))
        else {
            return;
        };
        let changes = cabinet_edit::role_changes(document, carcass, &request.definition);
        ui.small(if self.options.is_some(){format!("Keeps {} panel Parts and their user-authored features. Generated connections follow these settings.",changes.kept)}else{format!("Keeps {} panel(s) with their Parts, drilling and joints.",changes.kept)});
        if !changes.added.is_empty() {
            ui.small(crate::localization::localized_format!(
                "Adds: {}",
                "Ergänzungen: {}",
                changes.added.join(", ")
            ));
        }
        for (name, blocker) in &changes.removed {
            match blocker {
                Some(by) => ui.colored_label(
                    egui::Color32::LIGHT_RED,
                    crate::localization::localized_format!("Cannot remove {name}: {by} uses it. Delete {by} first or keep the panel.", "{name} kann nicht entfernt werden, weil {by} die Platte verwendet. Zuerst {by} löschen oder die Platte behalten."
                    ),
                ),
                None => ui.colored_label(
                    egui::Color32::LIGHT_YELLOW,
                    crate::localization::localized_format!("Removes {name} and its manufacturing record.", "Entfernt {name} und den zugehörigen Fertigungsdatensatz."),
                ),
            };
        }
    }
    fn show_origin(&mut self, ui: &mut egui::Ui, help: &str) -> bool {
        let mut changed = false;
        for (axis, f) in ["X", "Y", "Z"].iter().zip(&mut self.origin) {
            changed |= f.show(ui, &format!("Origin {axis}"), help);
        }
        changed
    }
    fn show_band(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = self.band.show(
            ui,
            crate::localization::text("Edge strip thickness"),
            crate::localization::text("Thickness of the glued strip. The finished size includes it, so the core is cut smaller by this amount per banded edge"),
        );
        changed |= self.allowance.show(
            ui,
            crate::localization::text("Strip trim allowance"),
            crate::localization::text(
                "Extra core per banded edge, trimmed flush after the strip is applied",
            ),
        );
        changed
    }
    /// Carcass fields linked to the diagram, in display order.
    fn linked_fields(&self) -> Vec<(Key, &DimensionField)> {
        let mut out = vec![
            (visual::WIDTH, &self.width),
            (visual::HEIGHT, &self.height),
            (visual::DEPTH, &self.depth),
        ];
        if let Some(options) = &self.options {
            out.extend(options.linked_fields());
        }
        if self.back == BackKind::Inset {
            out.push((visual::RECESS, &self.recess));
        }
        out.push((visual::SETBACK, &self.setback));
        out.push((visual::CLEARANCE, &self.clearance));
        if self.banded {
            out.push((visual::BAND[0], &self.band));
            out.push((visual::BAND[1], &self.allowance));
        }
        out.extend(
            visual::PLACEMENT
                .into_iter()
                .zip(self.origin.iter().chain([&self.rotation])),
        );
        out
    }
    fn schematic(
        &self,
        document: &Document,
        stocks: &[(EntityId, String, f64)],
    ) -> diagram::Diagram {
        let parameters = multicad_core::parameters::evaluate(document).ok();
        let value = |f: &DimensionField| {
            parameters
                .as_ref()
                .and_then(|p| diagram::value_of(f, document, p))
        };
        let thickness = |id: Option<EntityId>| {
            stocks
                .iter()
                .find(|(s, ..)| Some(*s) == id)
                .map(|(_, _, t)| *t)
        };
        let body = thickness(self.stock);
        let values = visual::Values {
            columns: self.options.as_ref().map_or(1, |o| o.columns),
            compartments: self
                .options
                .as_ref()
                .map_or(&[], |o| o.compartments.as_slice()),
            width: value(&self.width),
            height: value(&self.height),
            depth: value(&self.depth),
            toe: self.options.as_ref().and_then(|o| value(&o.toe)),
            rail_height: self.upper_rail.then(|| value(&self.rail_height)).flatten(),
            front_plinth: self.options.as_ref().is_some_and(|o| o.front_plinth),
            rear_plinth: self.options.as_ref().is_some_and(|o| o.rear_plinth),
            body,
            back: thickness(self.back_stock),
            recess: value(&self.recess),
            setback: value(&self.setback),
            shelves: self
                .options
                .as_ref()
                .map(|o| o.shelf_marks(document, body))
                .unwrap_or_default(),
            explicit: self.options.is_some(),
        };
        visual::carcass(
            &visual::Choices {
                construction: self.construction,
                back: self.back,
            },
            &values,
        )
    }
    fn show_carcass(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        stocks: &[(EntityId, String, f64)],
    ) -> bool {
        let mut changed = false;
        let mut link = std::mem::take(&mut self.link);
        link.invalid = diagram::first_invalid(document, self.linked_fields());
        let schematic = self.schematic(document, stocks);
        let values: Vec<(Key, String)> = self
            .linked_fields()
            .into_iter()
            .map(|(k, f)| (k, diagram::field_value(f)))
            .collect();
        let value = |key: Key| {
            values
                .iter()
                .find(|(k, _)| *k == key)
                .map_or_else(String::new, |(_, v)| v.clone())
        };
        link.diagram(
            ui,
            ("cabinet-diagram", self.feature),
            &schematic,
            260.,
            &value,
        );
        ui.small(crate::localization::text(
            "Schematic of this draft · click a dimension to edit it",
        ));
        ui.strong(crate::localization::text("Size"));
        changed |= link.field(
            ui,
            visual::WIDTH,
            &mut self.width,
            "cabinet-width",
            "Width",
            "Outside width",
        );
        changed |= link.field(
            ui,
            visual::HEIGHT,
            &mut self.height,
            "cabinet-height",
            if self.options.is_some() {
                "Floor-to-top height"
            } else {
                "Height"
            },
            "Outside height measured from the local floor datum",
        );
        changed |= link.field(
            ui,
            visual::DEPTH,
            &mut self.depth,
            "cabinet-depth",
            "Depth",
            "Outside depth, back included",
        );
        if let Some(options) = &mut self.options {
            changed |= options.show_compartments(ui, document);
            changed |= link.field(
                ui,
                visual::TOE,
                &mut options.toe,
                "cabinet-toe",
                "Toe-kick clearance",
                "Local floor to the bottom panel underside. Set a positive height for toe-kick panels.",
            );
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .checkbox(
                        &mut options.front_plinth,
                        crate::localization::text("Front toe-kick"),
                    )
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut options.rear_plinth,
                        crate::localization::text("Rear toe-kick"),
                    )
                    .changed();
            });
        }
        ui.separator();
        ui.strong(crate::localization::text("Construction"));
        let mut constructions = vec![(
            Construction::SidesFullHeight,
            "Full-height sides",
            "Sides run floor to top; the top and bottom fit between them. Side edges show on top.",
        )];
        if self.options.is_some() {
            constructions.push((
                Construction::OpenTop,
                "Open top",
                "The sides stand on the bottom. A vertical front rail leaves the top open.",
            ));
        }
        // Keep the original lid on saved full-width cabinets until explicitly changed.
        if self.options.is_none() || self.construction == Construction::TopBottomFullWidth {
            constructions.push((
                Construction::TopBottomFullWidth,
                "Full-width top and bottom",
                "The sides fit between the full-width top and bottom.",
            ));
        }
        let choices: Vec<Choice<'_, Construction>> = constructions
            .iter()
            .map(|(value, label, hint)| Choice {
                value: *value,
                label,
                hint,
                art: visual::construction_art(*value),
            })
            .collect();
        changed |= diagram::choice_grid(
            ui,
            "cabinet-construction",
            &mut self.construction,
            &choices,
            true,
        );
        if let Some((.., hint)) = constructions.iter().find(|c| c.0 == self.construction) {
            ui.small(*hint);
        }
        if self.construction == Construction::OpenTop {
            changed |= ui
                .checkbox(
                    &mut self.upper_rail,
                    crate::localization::text("Upper front rail"),
                )
                .changed();
            if self.upper_rail {
                changed |= self.rail_height.show(
                    ui,
                    crate::localization::text("Rail height"),
                    crate::localization::text(
                        "From the top edge down. Leave room for the side joints.",
                    ),
                );
            }
        }
        ui.strong(crate::localization::text("Back"));
        let backs = [
            (
                BackKind::None,
                "No back",
                "Open rear; the depth is the sides alone.",
            ),
            (
                BackKind::Inset,
                "Inset back",
                "A back panel set into the carcass, the recess in from the rear edges.",
            ),
            (
                BackKind::Overlay,
                "Overlay back",
                "A back panel over the rear edges; it is included in the outside depth.",
            ),
        ];
        let choices: Vec<Choice<'_, BackKind>> = backs
            .iter()
            .map(|(value, label, hint)| Choice {
                value: *value,
                label,
                hint,
                art: visual::back_art(*value),
            })
            .collect();
        changed |= diagram::choice_grid(ui, "cabinet-back", &mut self.back, &choices, true);
        if let Some((.., hint)) = backs.iter().find(|c| c.0 == self.back) {
            ui.small(*hint);
        }
        if self.back != BackKind::None {
            ui.label(crate::localization::text("Back material / stock"));
            changed |= stock_combo(
                ui,
                "cabinet-back-stock",
                stocks,
                &mut self.back_stock,
                false,
            )
            .0;
        }
        if self.back == BackKind::Inset {
            changed |= link.field(
                ui,
                visual::RECESS,
                &mut self.recess,
                "cabinet-recess",
                "Back recess",
                "Distance in from the rear edges",
            );
        }
        ui.separator();
        if self.options.is_none() {
            ui.label(crate::localization::text("Legacy shelf layout"));
            ui.horizontal(|ui| {
                changed |= ui
                    .radio_value(&mut self.offsets, false, crate::localization::text("Even"))
                    .changed();
                changed |= ui
                    .radio_value(
                        &mut self.offsets,
                        true,
                        crate::localization::text("Offsets"),
                    )
                    .changed();
            });
            if self.offsets {
                ui.label(crate::localization::text(
                    "Offsets from the interior bottom (mm, comma-separated)",
                ));
                changed |= ui
                    .add(
                        crate::controls::inspector_text_edit(&mut self.shelf_offsets)
                            .desired_width(ui.available_width()),
                    )
                    .changed();
            } else {
                changed |= crate::numeric_field::NumericField::new(
                    crate::localization::text("Count"),
                    "count",
                )
                .id(ui.make_persistent_id("cabinet-shelf-count"))
                .value(ui, &mut self.shelf_count, 0..=model::MAX_SHELVES as u32)
                .input
                .changed();
            }
        }
        let fit_title = format!(
            "Shelf setback and end clearance · {} · {}",
            diagram::field_value(&self.setback),
            diagram::field_value(&self.clearance)
        );
        let reveal = link.reveals(&[visual::SETBACK, visual::CLEARANCE]);
        diagram::section(
            ui,
            ("cabinet-shelf-fit", self.feature),
            &fit_title,
            reveal,
            |ui| {
                changed |= link.field(
                    ui,
                    visual::SETBACK,
                    &mut self.setback,
                    "cabinet-setback",
                    "Shelf setback",
                    "Minimum gap at the front. Legacy front-aligned shelves start exactly here.",
                );
                changed |= link.field(
                    ui,
                    visual::CLEARANCE,
                    &mut self.clearance,
                    "cabinet-clearance",
                    "Adjustable shelf clearance",
                    "Gap at each adjustable shelf end; fixed shelves meet their receiving sides",
                );
            },
        );
        let parameters = multicad_core::parameters::evaluate(document).ok();
        let numeric = |f: &DimensionField| {
            parameters
                .as_ref()
                .and_then(|p| fields::value(f, document, p).ok())
        };
        let body_t = stocks
            .iter()
            .find(|(id, ..)| Some(*id) == self.stock)
            .map(|(_, _, t)| *t);
        let back_t = stocks
            .iter()
            .find(|(id, ..)| Some(*id) == self.back_stock)
            .map(|(_, _, t)| *t);
        let available_depth = numeric(&self.depth).and_then(|d| {
            Some(
                match self.back {
                    BackKind::None => d,
                    BackKind::Inset => d - back_t? - numeric(&self.recess)?,
                    BackKind::Overlay => d - back_t?,
                } - numeric(&self.setback)?,
            )
        });
        let height = numeric(&self.height);
        if let Some(options) = &mut self.options {
            changed |= options.show(
                ui,
                document,
                stocks,
                body_t,
                height,
                available_depth,
                numeric(&self.setback),
                &mut link,
            );
        }
        ui.separator();
        let band_title = if self.banded {
            format!(
                "Edge banding · front edges {}",
                diagram::field_value(&self.band)
            )
        } else {
            "Edge banding · none".to_owned()
        };
        let reveal = link.reveals(&visual::BAND);
        diagram::section(
            ui,
            ("cabinet-banding", self.feature),
            &band_title,
            reveal,
            |ui| {
                changed |= ui
                    .checkbox(
                        &mut self.banded,
                        crate::localization::text("Edge-band the front edges"),
                    )
                    .on_hover_text(EDGE_BANDING_HELP)
                    .changed();
                if self.banded {
                    changed |= link.field(
                        ui,
                        visual::BAND[0],
                        &mut self.band,
                        "cabinet-band",
                        "Edge strip thickness",
                        "Thickness of the glued strip. The finished size includes it, so the core is cut smaller by this amount per banded edge",
                    );
                    changed |= link.field(
                        ui,
                        visual::BAND[1],
                        &mut self.allowance,
                        "cabinet-band-allowance",
                        "Strip trim allowance",
                        "Extra core per banded edge, trimmed flush after the strip is applied",
                    );
                }
            },
        );
        let placement_title = format!(
            "Placement · origin {}, {}, {} · rotation {}",
            diagram::field_value(&self.origin[0]),
            diagram::field_value(&self.origin[1]),
            diagram::field_value(&self.origin[2]),
            diagram::field_value(&self.rotation)
        );
        let reveal = link.reveals(&visual::PLACEMENT);
        let explicit = self.options.is_some();
        diagram::section(
            ui,
            ("cabinet-placement", self.feature),
            &placement_title,
            reveal,
            |ui| {
                let help = if explicit {
                    "World position of the local floor datum"
                } else {
                    "World position of the front-left-bottom corner"
                };
                for (index, axis) in ["X", "Y", "Z"].into_iter().enumerate() {
                    changed |= link.field(
                        ui,
                        visual::PLACEMENT[index],
                        &mut self.origin[index],
                        ("cabinet-origin", index),
                        &format!("Origin {axis}"),
                        help,
                    );
                }
                changed |= link.field(
                    ui,
                    visual::PLACEMENT[3],
                    &mut self.rotation,
                    "cabinet-rotation",
                    "Rotation",
                    if explicit {
                        "About +Z through the local floor datum"
                    } else {
                        "About +Z through the origin; unrotated, the front faces −Y"
                    },
                );
            },
        );
        if self.existing.is_none() {
            changed |= ui
                .checkbox(
                    &mut self.group,
                    crate::localization::text("Group the panels"),
                )
                .changed();
        }
        self.link = link;
        changed
    }
    /// Place the draft by moving one of its points onto other geometry.
    fn show_point_placement(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::localization::text("Place by point"));
            let label = if self.point_pick.is_some() {
                "Cancel Points"
            } else {
                "Choose Points"
            };
            if ui
                .button(crate::localization::text(label))
                .on_hover_text(crate::localization::text("Click a corner or edge midpoint of the new panel, then a vertex or edge midpoint on another part, or the world origin. Only the origin changes; plane, size and thickness stay."))
                .clicked()
            {
                self.toggle_point_pick();
            }
        });
        match self.point_pick {
            Some(points::PanelPointPick::Source) => {
                ui.small(crate::localization::text(
                    "1 · Click a source point on the panel draft (orange square).",
                ));
            }
            Some(points::PanelPointPick::Target { .. }) => {
                ui.small(crate::localization::text(
                    "2 · Click a target point on other geometry or the world origin (green ring).",
                ));
            }
            None => {
                if let Some(alignment) = self.alignment {
                    ui.small(crate::localization::localized_format!(
                        "Placed on {} · Enter applies, Escape cancels",
                        "Platziert auf {} · Enter übernimmt, Escape bricht ab",
                        alignment.target_label.to_lowercase()
                    ));
                }
            }
        }
    }
    fn show_name(&mut self, ui: &mut egui::Ui) -> bool {
        let label = ui.label(crate::localization::text("Name"));
        let typed = ui
            .add_enabled(
                self.existing.is_none(),
                crate::controls::inspector_text_edit(&mut self.name)
                    .id(ui.make_persistent_id("wood-part-name"))
                    .desired_width(ui.available_width()),
            )
            .labelled_by(label.id)
            .changed();
        self.name_generated &= !typed;
        if self.name_generated {
            ui.small(crate::localization::text(
                "Named from the panel stock; type to choose your own name.",
            ));
        }
        typed
    }
    fn show_panel(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let mut changed = false;
        if let Some(profile) = &self.profile {
            super::flat_panel::show_linked_outline(ui, document, profile);
        } else {
            changed |= self.show_panel_size(ui);
        }
        ui.add_space(5.);
        let tool = self.stamp.tool;
        changed |= controls::inspector_collapsing_open(
            ui,
            ("panel-grain", tool),
            crate::localization::text("Define Grain"),
            false,
            |ui| self.show_panel_grain(ui),
        )
        .body_returned
        .unwrap_or(false);
        if self.profile.is_some() {
            return changed;
        }
        changed |= controls::inspector_collapsing_open(
            ui,
            ("panel-edge-treatment", tool),
            crate::localization::text("Define Edge Treatment"),
            false,
            |ui| self.show_panel_edges(ui),
        )
        .body_returned
        .unwrap_or(false);
        if self.existing.is_none() {
            let placement = controls::inspector_collapsing_open(
                ui,
                ("new-panel-placement", tool),
                crate::localization::text("Placement"),
                false,
                |ui| self.show_panel_placement(ui, document),
            )
            .body_returned;
            changed |= placement.unwrap_or(false);
            if placement.is_none() && self.point_pick.is_some() {
                self.show_point_placement(ui);
            }
        } else {
            controls::form_section(ui, "Placement", None);
            changed |= self.show_panel_placement(ui, document);
        }
        changed
    }
    fn show_panel_placement(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let mut changed = false;
        if let Some(fields) = &mut self.placement {
            // An existing panel: plane and origin are shown as where the
            // Part is now, with a face direction and a turn (CAD-430).
            let parameters = multicad_core::parameters::evaluate(document).ok();
            let origin = parameters.as_ref().and_then(|p| {
                let mut out = [0.; 3];
                for (o, f) in out.iter_mut().zip(&self.origin) {
                    *o = fields::value(f, document, p).ok()?;
                }
                Some(out)
            });
            fields.follow(origin, self.plane);
            changed |= fields.show(ui);
            self.show_point_placement(ui);
            return changed;
        }
        ui.label(crate::localization::text("Plane"));
        controls::inspector_combo(ui, "panel-plane")
            .selected_text(crate::localization::text(if self.draft_basis.is_some() {
                "Oriented in the viewport"
            } else {
                match self.plane {
                    PanelPlane::Xy => "XY · thickness up",
                    PanelPlane::Xz => "XZ · thickness toward −Y",
                    PanelPlane::Yz => "YZ · thickness toward +X",
                }
            }))
            .show_ui(ui, |ui| {
                for (plane, label) in [
                    (PanelPlane::Xy, "XY · thickness up"),
                    (PanelPlane::Xz, "XZ · thickness toward −Y"),
                    (PanelPlane::Yz, "YZ · thickness toward +X"),
                ] {
                    if ui
                        .selectable_label(
                            self.draft_basis.is_none() && self.plane == plane,
                            crate::localization::text(label),
                        )
                        .clicked()
                    {
                        changed |= self.plane != plane || self.draft_basis.is_some();
                        self.plane = plane;
                        self.draft_basis = None;
                    }
                }
            });
        changed |= self.show_origin(ui, "World position of the panel's minimum corner");
        self.show_point_placement(ui);
        changed
    }
    fn show_panel_size(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = self.length.show(
            ui,
            crate::localization::text("Length"),
            crate::localization::text("Finished size along the plane's first axis"),
        );
        changed |= self.panel_width.show(
            ui,
            crate::localization::text("Width"),
            crate::localization::text("Finished size along the plane's second axis"),
        );
        changed
    }
    fn show_panel_grain(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        ui.label(crate::localization::text("Grain direction (this panel)"));
        ui.horizontal_wrapped(|ui| {
            for (axis, label, help) in [
                (
                    GrainAxis::U,
                    "Along length",
                    "Grain runs along the panel's length (u)",
                ),
                (
                    GrainAxis::V,
                    "Along width",
                    "Grain runs along the panel's width (v)",
                ),
                (
                    GrainAxis::Free,
                    "Any",
                    "No fixed grain: the cut may be turned either way",
                ),
            ] {
                changed |= ui
                    .radio_value(&mut self.grain, axis, crate::localization::text(label))
                    .on_hover_text(crate::localization::text(help))
                    .changed();
            }
        });
        panel_face_diagram(ui, &mut [false; 4], false, self.grain);
        changed
    }
    fn show_panel_edges(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = ui
            .checkbox(&mut self.banded, crate::localization::text(EDGE_BANDING))
            .on_hover_text(crate::localization::text(EDGE_BANDING_HELP))
            .changed();
        changed |= panel_face_diagram(ui, &mut self.edges, self.banded, self.grain);
        if self.banded {
            controls::form_instruction(
                ui,
                "The finished size includes the strips. The core is cut smaller.",
            );

            ui.label(crate::localization::text("Banded edges"));
            ui.horizontal_wrapped(|ui| {
                for (i, (label, help)) in BAND_EDGES.into_iter().enumerate() {
                    changed |= ui
                        .checkbox(&mut self.edges[i], crate::localization::text(label))
                        .on_hover_text(crate::localization::text(help))
                        .changed();
                }
            });
            if !self.edges.contains(&true) {
                ui.small(crate::localization::text(
                    "Click an edge in the diagram or tick it to add a strip.",
                ));
            }
            changed |= self.show_band(ui);
        }
        changed |= self.oversize.show(
            ui,
            crate::localization::text("Oversize"),
            crate::localization::text("Extra core added to both cut dimensions, for trimming"),
        );
        changed
    }
}

/// Wood-panel edge banding: a glued strip on a panel edge (CAD-373). Never
/// sheet-metal bending, which lives in the Sheet metal tool.
pub(super) const EDGE_BANDING: &str = "Edge banding (glued edge strip)";
pub(super) const EDGE_BANDING_HELP: &str = "Glues a thin veneer, ABS or PVC strip onto the chosen panel edges to cover the core. The finished size includes the strip; the core is cut smaller. This is wood-panel edge banding, not bending.";
/// Same order as `PanelEdges::bands` and the machining edge names.
pub(super) const BAND_EDGES: [(&str, &str); 4] = [
    (
        "Length start",
        "The end edge at length 0, running across the width",
    ),
    (
        "Length end",
        "The end edge at full length, running across the width",
    ),
    (
        "Width start",
        "The long side at width 0, running along the length",
    ),
    (
        "Width end",
        "The long side at full width, running along the length",
    ),
];

/// A top view of the panel face: length runs left to right, width bottom to
/// top. Faint lines show the grain direction (CAD-365); banded edges are drawn
/// as thick strips and, while banding is on, clicking an edge toggles it
/// (CAD-373). Returns whether an edge changed.
fn panel_face_diagram(
    ui: &mut egui::Ui,
    edges: &mut [bool; 4],
    banding: bool,
    grain: GrainAxis,
) -> bool {
    use egui::{Rect, Stroke, pos2, vec2};
    let width = controls::inspector_width(ui).min(220.);
    let height = (width * 0.5).max(60.);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
    let face = rect.shrink2(vec2(22., 14.));
    let strip = 7.;
    // u_start (left), u_end (right), v_start (bottom), v_end (top).
    let targets = [
        Rect::from_min_max(
            pos2(face.left() - strip, face.top()),
            pos2(face.left() + strip, face.bottom()),
        ),
        Rect::from_min_max(
            pos2(face.right() - strip, face.top()),
            pos2(face.right() + strip, face.bottom()),
        ),
        Rect::from_min_max(
            pos2(face.left(), face.bottom() - strip),
            pos2(face.right(), face.bottom() + strip),
        ),
        Rect::from_min_max(
            pos2(face.left(), face.top() - strip),
            pos2(face.right(), face.top() + strip),
        ),
    ];
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        face,
        2.,
        egui::Color32::from_rgb(196, 154, 108).gamma_multiply(0.55),
    );
    let grain_stroke = Stroke::new(1., egui::Color32::from_rgb(120, 86, 52));
    let lines = 7;
    match grain {
        GrainAxis::U => {
            for i in 1..lines {
                let y = face.top() + face.height() * i as f32 / lines as f32;
                painter.line_segment(
                    [pos2(face.left() + 4., y), pos2(face.right() - 4., y)],
                    grain_stroke,
                );
            }
        }
        GrainAxis::V => {
            for i in 1..(2 * lines) {
                let x = face.left() + face.width() * i as f32 / (2 * lines) as f32;
                painter.line_segment(
                    [pos2(x, face.top() + 4.), pos2(x, face.bottom() - 4.)],
                    grain_stroke,
                );
            }
        }
        GrainAxis::Free => {}
    }
    painter.text(
        face.center(),
        egui::Align2::CENTER_CENTER,
        crate::localization::text(match grain {
            GrainAxis::U => "Grain ⟷",
            GrainAxis::V => "Grain ↕",
            GrainAxis::Free => "Grain: any",
        }),
        egui::FontId::proportional(11.),
        ui.visuals().strong_text_color(),
    );
    let accent = ui.visuals().selection.bg_fill;
    let mut changed = false;
    for (i, target) in targets.into_iter().enumerate() {
        let sense = if banding {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let response = ui
            .interact(target, ui.id().with(("band-edge", i)), sense)
            .on_hover_text(format!("{}: {}", BAND_EDGES[i].0, BAND_EDGES[i].1));
        if banding && response.clicked() {
            edges[i] = !edges[i];
            changed = true;
        }
        let (a, b) = match i {
            0 => (face.left_top(), face.left_bottom()),
            1 => (face.right_top(), face.right_bottom()),
            2 => (face.left_bottom(), face.right_bottom()),
            _ => (face.left_top(), face.right_top()),
        };
        let stroke = if banding && edges[i] {
            Stroke::new(5., accent)
        } else if response.hovered() {
            Stroke::new(2., ui.visuals().strong_text_color())
        } else {
            Stroke::new(1., egui::Color32::GRAY)
        };
        painter.line_segment([a, b], stroke);
    }
    let text = ui.visuals().weak_text_color();
    let font = egui::FontId::proportional(10.);
    painter.text(
        pos2(face.center().x, rect.bottom() - 1.),
        egui::Align2::CENTER_BOTTOM,
        "Length →",
        font.clone(),
        text,
    );
    painter.text(
        pos2(rect.left() + 1., face.center().y),
        egui::Align2::LEFT_CENTER,
        "W",
        font,
        text,
    );
    changed
}

#[cfg(test)]
pub(in crate::modeling) mod tests {
    use super::*;
    use multicad_core::{
        commands::{Actor, Channel},
        document::{Entity, EntityData},
        materials::{Grain, Stock, prepare_library},
    };
    use multicad_model::Compiler;

    pub(in crate::modeling) fn session() -> Session {
        let mut s = Session::new(Document::new("Cabinet form").unwrap()).unwrap();
        let birch = Entity::new(
            "Birch",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [210, 180, 140, 255],
                section_hatch: None,
            },
        );
        let stock = |t: f64, name: &str| {
            LibraryDefinition::Stock(Stock {
                material: birch.id,
                paneling: None,
                specification: StockKind::Panel {
                    thickness_mm: t,
                    length_mm: 2500.,
                    width_mm: 1250.,
                    grain: Grain::AlongLength,
                },
            })
            .entity(EntityId::new(), name)
            .unwrap()
        };
        let entities = [birch.clone(), stock(18., "Ply 18"), stock(6., "Ply 6")];
        s.commit(prepare_library(&s, 0, Actor::local(Channel::Ui), &entities).unwrap())
            .unwrap();
        s
    }

    #[test]
    fn form_builds_a_carcass_and_reopens_it_from_any_panel() {
        let mut s = session();
        let mut form = CabinetPanel::new(s.document(), "Base".into());
        // Thickest stock for the carcass, thinnest for an inset back.
        assert_eq!(form.back, BackKind::Inset);
        form.shelf_count = 2;
        let command = form.request(s.document(), true).unwrap();
        assert_eq!(command.edit_id(), None);
        let prepared = command.prepare(&s, Actor::local(Channel::Ui)).unwrap();
        assert_eq!(prepared.outputs.len(), 7);
        let model = Compiler::default()
            .compile(prepared.prepared.document(), 1)
            .unwrap();
        let list = model.cut_list(prepared.prepared.document()).unwrap();
        let top = list.iter().find(|r| r.name == "Base top").unwrap();
        assert_eq!(top.cut.finished_mm, [564., 560.]);
        assert_eq!(top.cut.core_mm, [564., 558.]);
        let shelf_feature = list
            .iter()
            .find(|r| r.name == "Base shelf 2")
            .unwrap()
            .feature;
        s.commit(prepared.prepared).unwrap();

        // Opening a shelf opens the carcass; fewer shelves remove one Part.
        let mut edit = CabinetPanel::existing(s.document(), shelf_feature).unwrap();
        assert_eq!(edit.kind, Kind::Carcass);
        assert_eq!(edit.shelf_count, 2);
        edit.shelf_count = 1;
        let prepared = edit
            .request(s.document(), true)
            .unwrap()
            .prepare(&s, Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(prepared.outputs.len(), 6);
        // Malformed offsets are reported, not guessed.
        edit.offsets = true;
        edit.shelf_offsets = "100, four".into();
        assert!(
            edit.request(s.document(), true)
                .unwrap_err()
                .contains("four")
        );
    }

    #[test]
    fn form_places_a_banded_panel_and_edits_it_in_place() {
        let mut s = session();
        let mut form = CabinetPanel::new(s.document(), "Shelf board".into());
        form.kind = Kind::Panel;
        form.edges = [false, false, true, false];
        let command = form.request(s.document(), true).unwrap();
        let prepared = command.prepare(&s, Actor::local(Channel::Ui)).unwrap();
        let feature = prepared.outputs[0].feature;
        let list = Compiler::default()
            .compile(prepared.prepared.document(), 1)
            .unwrap()
            .cut_list(prepared.prepared.document())
            .unwrap();
        assert_eq!(list[0].cut.core_mm, [800., 398.]);
        s.commit(prepared.prepared).unwrap();
        let mut edit = CabinetPanel::existing(s.document(), feature).unwrap();
        assert_eq!(edit.kind, Kind::Panel);
        assert_eq!(edit.edges, [false, false, true, false]);
        edit.length = field(900., "mm");
        let command = edit.request(s.document(), true).unwrap();
        assert_eq!(command.edit_id(), Some(feature));
        let prepared = command.prepare(&s, Actor::local(Channel::Ui)).unwrap();
        assert_eq!(prepared.outputs[0].feature, feature);
    }

    #[test]
    fn edge_banding_is_named_explained_and_toggled_from_the_edge_diagram() {
        let s = session();
        let mut form = CabinetPanel::panel(s.document(), "Shelf board".into());
        let ctx = egui::Context::default();
        crate::theme::configure(&ctx);
        ctx.all_styles_mut(|style| style.animation_time = 0.);
        for _ in 0..3 {
            inspector_frame(&ctx, &mut form, &s, vec![]).drop_without_applying_deltas();
        }
        let stamp = form.stamp();
        inspector_click(&ctx, &mut form, &s, "Define Edge Treatment");
        assert_eq!(form.stamp(), stamp);
        let output = inspector_frame(&ctx, &mut form, &s, vec![]);
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => {
                    Some((text.galley.text().to_owned(), text.pos, text.galley.size()))
                }
                _ => None,
            })
            .collect();
        output.drop_without_applying_deltas();
        let has = |t: &str| texts.iter().any(|(text, ..)| text == t);
        assert!(
            has(EDGE_BANDING)
                && has("The finished size includes the strips. The core is cut smaller.")
        );
        assert!(
            !texts
                .iter()
                .any(|(t, ..)| t.contains("ending") && !t.contains("not bending"))
        );
        assert!(has("Banded edges") && has("Edge strip thickness") && has("Strip trim allowance"));
        assert!(has(
            "Click an edge in the diagram or tick it to add a strip."
        ));
        // Click the left (length start) edge in the diagram.
        let (_, w, size) = texts.iter().find(|(t, ..)| t == "W").unwrap().clone();
        let at = egui::pos2(w.x - 1. + 22., w.y + size.y * 0.5);
        for pressed in [true, false] {
            inspector_frame(
                &ctx,
                &mut form,
                &s,
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
        assert_eq!(form.edges, [true, false, false, false]);
        inspector_click(&ctx, &mut form, &s, "Width start");
        assert_eq!(form.edges, [true, false, true, false]);
        let Ok(CabinetCommand::Panel { panel, .. }) = form.request(s.document(), true) else {
            panic!("panel request")
        };
        let [u_start, u_end, v_start, v_end] = panel.edges.bands();
        assert!(u_start.is_some() && v_start.is_some() && u_end.is_none() && v_end.is_none());
        // Clicking the edge again removes its strip.
        for pressed in [true, false] {
            inspector_frame(
                &ctx,
                &mut form,
                &s,
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
        assert_eq!(form.edges, [false, false, true, false]);
    }

    #[test]
    fn new_panels_default_to_any_grain_and_show_the_chosen_direction_on_the_face() {
        let mut s = session();
        let mut form = CabinetPanel::panel(s.document(), "Shelf".into());
        assert_eq!(form.grain, GrainAxis::Free);
        let ctx = egui::Context::default();
        crate::theme::configure(&ctx);
        ctx.all_styles_mut(|style| style.animation_time = 0.);
        let texts = |form: &mut CabinetPanel| -> Vec<String> {
            let output = inspector_frame(&ctx, form, &s, vec![]);
            let t = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect();
            output.drop_without_applying_deltas();
            t
        };
        for _ in 0..2 {
            texts(&mut form);
        }
        let stamp = form.stamp();
        inspector_click(&ctx, &mut form, &s, "Define Grain");
        assert_eq!(form.stamp(), stamp);
        let shown = texts(&mut form);
        assert!(shown.iter().any(|t| t == "Grain direction (this panel)"));
        assert!(shown.iter().any(|t| t == "Grain: any"));
        inspector_click(&ctx, &mut form, &s, "Along width");
        assert_eq!(form.grain, GrainAxis::V);
        assert!(texts(&mut form).iter().any(|t| t == "Grain ↕"));
        inspector_click(&ctx, &mut form, &s, "Any");
        assert_eq!(form.grain, GrainAxis::Free);
        // Committing and reopening keep Any.
        let command = form.request(s.document(), true).unwrap();
        let prepared = command.prepare(&s, Actor::local(Channel::Ui)).unwrap();
        let feature = prepared.outputs[0].feature;
        s.commit(prepared.prepared).unwrap();
        assert_eq!(
            multicad_core::model::read_panel(s.document(), feature)
                .unwrap()
                .grain,
            GrainAxis::Free
        );
        assert_eq!(
            CabinetPanel::existing(s.document(), feature).unwrap().grain,
            GrainAxis::Free
        );
    }

    #[test]
    fn reopening_a_banded_panel_keeps_its_saved_banding_and_grain() {
        let mut s = session();
        let mut form = CabinetPanel::panel(s.document(), "Side".into());
        form.edges = [true, false, false, true];
        form.grain = GrainAxis::V;
        let command = form.request(s.document(), true).unwrap();
        let CabinetCommand::Panel { panel: saved, .. } = &command else {
            panic!("panel")
        };
        let saved = saved.clone();
        let prepared = command.prepare(&s, Actor::local(Channel::Ui)).unwrap();
        let feature = prepared.outputs[0].feature;
        s.commit(prepared.prepared).unwrap();
        let before = s.document().clone();
        let mut edit = CabinetPanel::existing(s.document(), feature).unwrap();
        let ctx = egui::Context::default();
        for _ in 0..2 {
            inspector_frame(&ctx, &mut edit, &s, vec![]).drop_without_applying_deltas();
        }
        assert_eq!(s.document(), &before);
        let Ok(CabinetCommand::Panel { panel, .. }) = edit.request(s.document(), true) else {
            panic!("panel")
        };
        assert_eq!(panel.edges, saved.edges);
        assert_eq!(panel.grain, GrainAxis::V);
    }

    #[test]
    fn toggling_one_panel_edge_keeps_the_other_saved_strip_dimensions() {
        let mut s = session();
        let form = CabinetPanel::panel(s.document(), "Mixed edge strips".into());
        let mut command = form.request(s.document(), true).unwrap();
        let CabinetCommand::Panel { panel, .. } = &mut command else {
            panic!("panel request")
        };
        let edges = PanelEdges {
            u_start: Some(Band {
                thickness: length(1.5),
                allowance: None,
            }),
            u_end: Some(Band {
                thickness: length(3.),
                allowance: Some(length(0.25)),
            }),
            ..PanelEdges::default()
        };
        panel.edges = edges.clone();
        let prepared = command.prepare(&s, ui()).unwrap();
        let feature = prepared.outputs[0].feature;
        s.commit(prepared.prepared).unwrap();

        let mut edit = CabinetPanel::existing(s.document(), feature).unwrap();
        let ctx = egui::Context::default();
        crate::theme::configure(&ctx);
        ctx.all_styles_mut(|style| style.animation_time = 0.);
        for _ in 0..2 {
            inspector_frame(&ctx, &mut edit, &s, vec![]).drop_without_applying_deltas();
        }
        inspector_click(&ctx, &mut edit, &s, "Define Edge Treatment");
        inspector_click(&ctx, &mut edit, &s, "Width start");
        let command = edit.request(s.document(), true).unwrap();
        let CabinetCommand::Panel { panel, .. } = &command else {
            panic!("panel edit")
        };
        let expected = PanelEdges {
            v_start: Some(Band {
                thickness: length(1.5),
                allowance: Some(length(0.)),
            }),
            ..edges
        };
        assert_eq!(panel.edges, expected);
        let prepared = command.prepare(&s, ui()).unwrap();
        s.commit(prepared.prepared).unwrap();
        assert_eq!(
            model::read_panel(s.document(), feature).unwrap().edges,
            expected
        );

        let mut reopened = CabinetPanel::existing(s.document(), feature).unwrap();
        reopened.band = field(4., "mm");
        let CabinetCommand::Panel { panel, .. } = reopened.request(s.document(), true).unwrap()
        else {
            panic!("panel edit")
        };
        let band = Band {
            thickness: length(4.),
            allowance: Some(length(0.)),
        };
        assert_eq!(
            panel.edges.bands(),
            [Some(&band), Some(&band), Some(&band), None]
        );
    }

    fn ui() -> Actor {
        Actor::local(Channel::Ui)
    }
    /// The reported fixture: 600 × 720 × 560 mm, 18 mm stock, inset back and
    /// one shelf, committed as "Cabinet 1".
    fn cabinet_fixture() -> (Session, EntityId, EntityId) {
        let mut s = session();
        let form = CabinetPanel::new(s.document(), "Cabinet 1".into());
        assert_eq!(form.back, BackKind::Inset);
        let CabinetCommand::Carcass { request, .. } = form.request(s.document(), true).unwrap()
        else {
            panic!("carcass")
        };
        let carcass = request.carcass;
        let prepared = model::prepare_carcass(&s, s.revision(), ui(), &request).unwrap();
        Compiler::default()
            .compile(prepared.model.prepared.document(), 1)
            .unwrap();
        s.commit(prepared.model.prepared).unwrap();
        let group = model::read_carcass(s.document(), carcass)
            .unwrap()
            .group
            .unwrap();
        (s, carcass, group)
    }
    fn drill(s: &mut Session, name: &str, target: EntityId) -> EntityId {
        let p = model::prepare_machining(
            s,
            s.revision(),
            ui(),
            name,
            &model::MachiningDefinition {
                generated_by: None,
                kind: model::MachiningKind::Drill {
                    holes: vec![[length(100.), length(100.)]],
                    diameter: length(5.),
                    depth: Some(length(10.)),
                },
                face: model::MachiningFace::Top,
                targets: vec![target],
                suppressed: false,
            },
        )
        .unwrap();
        Compiler::default()
            .compile(p.model.prepared.document(), 1)
            .unwrap();
        s.commit(p.model.prepared).unwrap();
        p.operation
    }

    #[test]
    fn selecting_the_cabinet_group_reopens_its_saved_definition() {
        let (s, carcass, group) = cabinet_fixture();
        let d = s.document();
        let panels = model::carcass_panels(d, carcass).unwrap();
        // Group, carcass, any panel Part and any panel feature resolve.
        let target = cabinet_edit::carcass_target(d, group).expect("group opens the cabinet");
        assert_eq!(target.carcass, carcass);
        assert_eq!(target.name, "Cabinet 1");
        for id in [carcass, panels[2].1, panels[3].2] {
            assert_eq!(
                cabinet_edit::carcass_target(d, id).unwrap().carcass,
                carcass
            );
        }
        let form = CabinetPanel::existing(d, target.feature).unwrap();
        assert_eq!(form.kind, Kind::Carcass);
        assert_eq!(form.existing, Some(carcass));
        assert_eq!(form.name, "Cabinet 1");
        let value = |f: &DimensionField| match f.resolve(d).unwrap() {
            Dimension::Literal { value, .. } => value,
            _ => panic!("literal"),
        };
        assert_eq!(
            [value(&form.width), value(&form.height), value(&form.depth)],
            [600., 720., 560.]
        );
        assert_eq!(form.back, BackKind::Inset);
        assert_eq!(value(&form.recess), 10.);
        assert!(!form.offsets);
        assert_eq!(form.shelf_count, 1);
        // A rectangle panel or unrelated entity is not a cabinet.
        let mut rect = CabinetPanel::new(d, "Loose".into());
        rect.kind = Kind::Panel;
        let p = rect.request(d, true).unwrap().prepare(&s, ui()).unwrap();
        let loose = p.outputs[0].body;
        assert!(cabinet_edit::carcass_target(p.prepared.document(), loose).is_none());
        assert!(cabinet_edit::carcass_target(d, d.id()).is_none());
    }

    #[test]
    fn width_and_shelf_edit_applies_once_keeps_identities_and_drilling() {
        let (mut s, carcass, group) = cabinet_fixture();
        let before_panels = model::carcass_panels(s.document(), carcass).unwrap();
        let left = before_panels
            .iter()
            .find(|(r, ..)| *r == model::PanelRole::LeftSide)
            .unwrap()
            .2;
        let holes = drill(&mut s, "Hinge holes", left);
        let before = s.document().clone();
        let revision = s.revision();
        let target = cabinet_edit::carcass_target(s.document(), group).unwrap();
        let mut form = CabinetPanel::existing(s.document(), target.feature).unwrap();
        form.width = field(800., "mm");
        form.shelf_count = 2;
        form.stamp.changed();
        // Visual dimensions follow the draft before Preview.
        let guide = form.guide(s.document(), revision).unwrap().clone();
        let labels: Vec<_> = guide.dimensions.iter().map(|d| d.label.as_str()).collect();
        assert_eq!(labels, ["Width 800 mm", "Height 720 mm", "Depth 560 mm"]);
        assert_eq!(guide.shelves.len(), 2);
        assert_eq!(guide.edges.len(), 12);
        let changes = cabinet_edit::role_changes(
            s.document(),
            carcass,
            &match form.request(s.document(), true).unwrap() {
                CabinetCommand::Carcass { request, .. } => request.definition,
                _ => unreachable!(),
            },
        );
        assert_eq!(changes.kept, 6, "sides, top, bottom, back, shelf 1");
        assert_eq!(changes.added, ["shelf 2"]);
        assert!(changes.removed.is_empty());
        let command = form.request(s.document(), true).unwrap();
        assert!(
            matches!(command, CabinetCommand::Carcass { existing: Some(id), .. } if id == carcass)
        );
        let prepared = command.prepare(&s, ui()).unwrap();
        let model = Compiler::default()
            .compile(prepared.prepared.document(), 1)
            .unwrap();
        let list = model.cut_list(prepared.prepared.document()).unwrap();
        let top = list.iter().find(|r| r.name == "Cabinet 1 top").unwrap();
        assert_eq!(top.cut.finished_mm[0], 764.);
        s.commit(prepared.prepared).unwrap();
        assert_eq!(s.revision(), revision + 1, "one undoable edit");
        let d = s.document();
        assert_eq!(model::carcasses(d).count(), 1, "no Cabinet 2");
        let after = model::carcass_panels(d, carcass).unwrap();
        for panel in &before_panels {
            assert!(after.contains(panel), "retained identity {panel:?}");
        }
        assert_eq!(after.len(), before_panels.len() + 1);
        let added = after.iter().find(|p| !before_panels.contains(p)).unwrap();
        assert!(d.hierarchy().members[&group].contains(&added.2));
        assert_eq!(model::machinings_of(d, left), vec![holes]);
        s.undo(s.revision(), ui()).unwrap();
        assert_eq!(s.document(), &before);
    }

    #[test]
    fn removing_a_drilled_shelf_is_named_and_refused_without_source_change() {
        let (mut s, carcass, group) = cabinet_fixture();
        let shelf = model::carcass_panels(s.document(), carcass)
            .unwrap()
            .into_iter()
            .find(|(r, ..)| matches!(r, model::PanelRole::Shelf { .. }))
            .unwrap()
            .2;
        drill(&mut s, "Shelf pins", shelf);
        let before = s.document().clone();
        let target = cabinet_edit::carcass_target(s.document(), group).unwrap();
        let mut form = CabinetPanel::existing(s.document(), target.feature).unwrap();
        form.shelf_count = 0;
        let CabinetCommand::Carcass { request, .. } = form.request(s.document(), true).unwrap()
        else {
            panic!("carcass")
        };
        let changes = cabinet_edit::role_changes(s.document(), carcass, &request.definition);
        assert!(changes.blocked());
        assert_eq!(
            changes.removed,
            [(
                "Cabinet 1 shelf 1".to_string(),
                Some("Shelf pins".to_string())
            )]
        );
        let error = form
            .request(s.document(), true)
            .unwrap()
            .prepare(&s, ui())
            .unwrap_err();
        assert!(error.contains("Shelf pins"), "{error}");
        assert_eq!(s.document(), &before);
    }

    #[test]
    fn envelope_guide_paints_dimensions_and_rejects_invalid_drafts() {
        let (s, _, group) = cabinet_fixture();
        let target = cabinet_edit::carcass_target(s.document(), group).unwrap();
        let mut form = CabinetPanel::existing(s.document(), target.feature).unwrap();
        let guide = form.guide(s.document(), s.revision()).unwrap().clone();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
        let mut camera = crate::camera::Camera::default();
        let points: Vec<[f32; 3]> = guide
            .edges
            .iter()
            .flatten()
            .map(|p| p.map(|v| v as f32))
            .collect();
        camera.fit(&points, rect);
        let ctx = egui::Context::default();
        let mut labels = 0;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            labels = guide.paint(ui.painter(), camera, rect);
        });
        output.textures_delta.clear();
        assert_eq!(labels, 4, "three envelope dimensions and one shelf height");
        // A draft the planner refuses has no guide, like Preview.
        form.width = field(20., "mm");
        form.stamp.changed();
        assert!(form.guide(s.document(), s.revision()).is_none());
    }

    fn inspector_frame(
        ctx: &egui::Context,
        form: &mut CabinetPanel,
        s: &Session,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320., 2600.),
                )),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                let _ = form.show(ui, s.document(), true, PreviewState::Idle);
            },
        )
    }
    fn inspector_click(ctx: &egui::Context, form: &mut CabinetPanel, s: &Session, label: &str) {
        let output = inspector_frame(ctx, form, s, vec![]);
        let at = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing inspector control {label}"));
        output.drop_without_applying_deltas();
        for pressed in [true, false] {
            inspector_frame(
                ctx,
                form,
                s,
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
        for _ in 0..3 {
            inspector_frame(ctx, form, s, vec![]).drop_without_applying_deltas();
        }
    }
    #[test]
    fn compartment_selection_highlights_and_edits_only_one_opening() {
        let s = session();
        let mut form = CabinetPanel::cabinet(s.document(), "Zones".into());
        let ctx = egui::Context::default();
        for label in [
            "Compartments",
            "Above shelf 1",
            "Double",
            "System 32 hole rows",
        ] {
            inspector_click(&ctx, &mut form, &s, label);
        }
        let guide = form.guide(s.document(), s.revision()).unwrap();
        assert_eq!(guide.selected_bay, Some(1));
        inspector_click(&ctx, &mut form, &s, "Base opening");
        inspector_click(&ctx, &mut form, &s, "Single");
        assert_eq!(
            form.guide(s.document(), s.revision()).unwrap().selected_bay,
            Some(0)
        );
        let cfg = form.options.as_ref().unwrap().spec(s.document()).unwrap();
        assert_eq!(cfg.compartments.len(), 2);
        assert_eq!(cfg.compartments[0].doors, 1);
        assert_eq!(cfg.compartments[1].doors, 2);
        assert!(cfg.compartments[1].pins);
        let prepared = form
            .request(s.document(), true)
            .unwrap()
            .prepare(&s, ui())
            .unwrap();
        let doc = prepared.prepared.document();
        let fitting = model::cabinet_fittings(doc).next().unwrap();
        assert!(cabinet_edit::carcass_target(doc, fitting.id).is_some());
        Compiler::default().compile(doc, 1).unwrap();
    }
    #[test]
    fn wardrobe_columns_preserve_spans_and_fittings_when_reopened() {
        let s = session();
        let mut form = CabinetPanel::cabinet(s.document(), "Wardrobe".into());
        form.width = field(1200., "mm");
        form.height = field(1800., "mm");
        let ctx = egui::Context::default();
        for label in [
            "3",
            "Join next",
            "Double",
            "Piano",
            "2:1",
            "Left",
            "Clothes rail",
        ] {
            inspector_click(&ctx, &mut form, &s, label);
        }
        let cfg = form.options.as_ref().unwrap().spec(s.document()).unwrap();
        assert_eq!(cfg.columns, 3);
        assert_eq!(
            cfg.compartments,
            [model::CabinetCompartment {
                doors: 2,
                span: 2,
                hinge: model::CabinetHinge::Piano,
                lip: model::CabinetLip::Left,
                left_percent: 200. / 3.,
                rail_drop_mm: 80,
                ..Default::default()
            }]
        );
        let guide = form.guide(s.document(), s.revision()).unwrap();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
        let mut camera = crate::camera::Camera {
            perspective: false,
            ..Default::default()
        };
        camera.look_from([0., -1., 0.]);
        camera.fit(&guide.fit_points(), rect);
        let pick = |x| {
            let [u, v, _] = camera.project([x, 0., 200.], rect);
            guide.opening_at(camera, rect, egui::pos2(u, v))
        };
        assert_eq!(pick(200.), Some(0));
        assert_eq!(pick(600.), Some(0));
        assert_eq!(pick(1000.), Some(model::opening_key(0, 2)));
        form.options
            .as_mut()
            .unwrap()
            .select_opening(model::opening_key(0, 2));
        inspector_click(&ctx, &mut form, &s, "Single");
        form.options.as_mut().unwrap().select_opening(0);
        // Joining across a configured neighbour must not destroy its contents.
        inspector_click(&ctx, &mut form, &s, "Join next");
        let cfg = form.options.as_ref().unwrap().spec(s.document()).unwrap();
        assert_eq!(cfg.compartments.len(), 2);
        assert_eq!(cfg.compartments[0].span, 2);
        assert_eq!(cfg.compartments[1].doors, 1);
        assert_eq!(cfg.compartments[1].hinge, model::CabinetHinge::Swing);
        let prepared = form
            .request(s.document(), true)
            .unwrap()
            .prepare(&s, ui())
            .unwrap();
        let doc = prepared.prepared.document();
        let fitting = model::cabinet_fittings(doc).next().unwrap();
        let target = cabinet_edit::carcass_target(doc, fitting.id).unwrap();
        let reopened = CabinetPanel::existing(doc, target.feature).unwrap();
        assert_eq!(reopened.options.unwrap().spec(doc).unwrap(), cfg);
    }

    #[test]
    fn open_top_rail_is_independent_of_toe_kicks_in_preview() {
        let s = session();
        let mut form = CabinetPanel::cabinet(s.document(), "Rail controls".into());
        let ctx = egui::Context::default();
        for (label, expected) in [
            ("Open top", true),
            ("Front toe-kick", true),
            ("Upper front rail", false),
            ("Rear toe-kick", false),
            ("Upper front rail", true),
        ] {
            inspector_click(&ctx, &mut form, &s, label);
            let guide = form.guide(s.document(), s.revision()).unwrap();
            assert_eq!(
                guide.notes.iter().any(|(_, n)| n == "upper front rail"),
                expected
            );
            let prepared = form
                .request(s.document(), true)
                .unwrap()
                .prepare(&s, ui())
                .unwrap();
            let doc = prepared.prepared.document();
            let native = Compiler::default().compile(doc, 1).unwrap();
            let cuts = native.cut_list(doc).unwrap();
            assert!(!cuts.iter().any(|r| r.name == "Rail controls top"));
            assert_eq!(
                cuts.iter()
                    .any(|r| r.name == "Rail controls upper front rail"),
                expected
            );
        }
    }

    #[test]
    fn explicit_cabinet_inspector_add_remove_and_support_controls_keep_the_retained_row() {
        let s = session();
        let original = s.document().clone();
        let mut form = CabinetPanel::cabinet(s.document(), "Interactive controls".into());
        let ctx = egui::Context::default();
        let initial = form.guide(s.document(), s.revision()).unwrap().edges.len();
        for (label, extra) in [
            ("Front toe-kick", 4),
            ("Rear toe-kick", 8),
            ("Front toe-kick", 4),
            ("Rear toe-kick", 0),
        ] {
            inspector_click(&ctx, &mut form, &s, label);
            assert_eq!(
                form.guide(s.document(), s.revision()).unwrap().edges.len(),
                initial + extra
            );
        }
        inspector_click(&ctx, &mut form, &s, "Add shelf");
        let cfg = form.options.as_ref().unwrap().spec(s.document()).unwrap();
        assert_eq!(
            cfg.shelves.iter().map(|s| s.key).collect::<Vec<_>>(),
            [0, 1]
        );
        let retained = cfg.shelves[1].clone();
        inspector_click(&ctx, &mut form, &s, "Remove shelf");
        let cfg = form.options.as_ref().unwrap().spec(s.document()).unwrap();
        assert_eq!(cfg.shelves, [retained]);
        inspector_click(&ctx, &mut form, &s, "System 32 adjustable");
        let cfg = form.options.as_ref().unwrap().spec(s.document()).unwrap();
        assert_eq!(cfg.shelves[0].key, 1);
        assert!(matches!(
            cfg.shelves[0].support,
            model::ShelfSupport::System32 { .. }
        ));
        assert!(cfg.shelves[0].stock.is_none());
        let prepared = form
            .request(s.document(), true)
            .unwrap()
            .prepare(&s, ui())
            .unwrap();
        Compiler::default()
            .compile(prepared.prepared.document(), s.revision() + 1)
            .unwrap();
        assert_eq!(
            s.document(),
            &original,
            "inspector changes and preview are source neutral"
        );
    }
    #[test]
    fn explicit_cabinet_inspector_reopens_owned_connections_and_guides_actual_datums() {
        let mut s = session();
        let mut form = CabinetPanel::cabinet(s.document(), "Cabinet controls".into());
        let mut cfg = form.options.as_ref().unwrap().spec(s.document()).unwrap();
        let thin = panel_stocks(s.document())
            .into_iter()
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .unwrap()
            .0;
        cfg.shelves.push(model::CabinetShelf {
            key: 3,
            underside: length(0.),
            depth: length(350.),
            rear_setback: Some(length(0.)),
            stock: Some(thin),
            support: model::ShelfSupport::System32 { level: 3 },
        });
        form.options = Some(CabinetFields::of(&cfg).unwrap());
        let guide = form.guide(s.document(), s.revision()).unwrap();
        assert!(
            guide
                .dimensions
                .iter()
                .any(|d| d.label.contains("Toe clearance 100 mm"))
        );
        assert!(
            guide
                .dimensions
                .iter()
                .any(|d| d.label == "Floor-to-top 720 mm")
        );
        assert!(
            guide
                .notes
                .iter()
                .any(|(_, label)| label.contains("Local floor datum"))
        );
        assert!(
            guide
                .shelves
                .iter()
                .any(|s| s.adjustable == Some(false) && s.label.contains("underside 360 mm"))
        );
        assert!(
            guide
                .shelves
                .iter()
                .any(|s| s.adjustable == Some(true) && s.label.contains("System 32 L3"))
        );
        let CabinetCommand::Carcass { request, .. } = form.request(s.document(), true).unwrap()
        else {
            unreachable!()
        };
        let created = model::prepare_carcass(&s, s.revision(), ui(), &request).unwrap();
        let id = created.carcass;
        Compiler::default()
            .compile(created.model.prepared.document(), s.revision() + 1)
            .unwrap();
        s.commit(created.model.prepared).unwrap();
        let mut reopened =
            CabinetPanel::existing(s.document(), created.panels[0].1.feature).unwrap();
        assert_eq!(
            reopened
                .options
                .as_ref()
                .unwrap()
                .spec(s.document())
                .unwrap(),
            cfg
        );
        let mut remove = cfg.clone();
        remove.shelves.remove(0);
        reopened.options = Some(CabinetFields::of(&remove).unwrap());
        let CabinetCommand::Carcass { request, .. } = reopened.request(s.document(), true).unwrap()
        else {
            unreachable!()
        };
        let changes = cabinet_edit::role_changes(s.document(), id, &request.definition);
        assert!(!changes.blocked());
        assert_eq!(changes.removed.len(), 1);
        assert!(changes.removed[0].1.is_none());
        let original = s.document().clone();
        let owned_cut = model::panel_joint_cuts(s.document())
            .find(|e| {
                model::read_panel_joint(
                    s.document(),
                    model::read_panel_joint_cut(s.document(), e.id)
                        .unwrap()
                        .joint,
                )
                .unwrap()
                .generated_by
                    == Some(id)
            })
            .unwrap()
            .id;
        let mut controller = super::super::ModelToolController::default();
        controller.set_backend(Box::new(super::super::native_fixture::NativeBackend::new()));
        controller
            .begin_existing(&s, &Default::default(), owned_cut, Channel::Ui)
            .unwrap();
        assert_eq!(controller.label(), "Cabinet");
        assert_eq!(s.document(), &original);
    }
}

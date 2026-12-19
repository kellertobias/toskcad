//! Weldment inspector: create tube and profile members from the solid lines
//! of a sketch or from a point pair, or edit one member in place. Profile
//! stock is shared with Project → Materials.
mod linked;
mod visual;
#[cfg(test)]
mod visual_tests;
use super::{
    FormStamp, PreviewState,
    diagram::DiagramLink,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
    gizmo::PlacementViewport,
    member_placement::{MemberPlacement, Pose},
};
use crate::{controls, egui};
use multicad_core::{
    commands::{Actor, Session},
    constraint_sketch::Dimension,
    document::{Document, EntityData, EntityId},
    materials::{self, LibraryDefinition, ProfileShape, StockKind},
    model::{
        self, AxisAnchor, BodyOutput, ConnectionDefinition, CreatedBody, MemberDefinition,
        MemberPath, MemberRequest, ModelPrepared, WeldDefinition, angle, length,
    },
};
use std::collections::BTreeSet;

/// The typed intent sent to native preview and Apply.
#[derive(Clone, Debug)]
pub enum WeldmentCommand {
    Members {
        requests: Vec<MemberRequest>,
        group: Option<String>,
    },
    EditMember {
        feature: EntityId,
        member: Box<MemberDefinition>,
    },
    /// Add a weld to a connection, or edit an existing weld by ID.
    Weld {
        existing: Option<EntityId>,
        weld: Box<WeldDefinition>,
    },
    ScheduleOrder {
        order: Vec<EntityId>,
    },
    /// Create a connection, or edit an existing one by ID.
    Connection {
        existing: Option<EntityId>,
        name: String,
        connection: ConnectionDefinition,
    },
    Connections(Vec<(String, ConnectionDefinition)>),
}
fn member_outputs(
    document: &Document,
    parts: impl IntoIterator<Item = EntityId>,
) -> Vec<CreatedBody> {
    parts
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|body| {
            Some(CreatedBody {
                feature: model::member_feature(document, body)?,
                body,
            })
        })
        .collect()
}

impl WeldmentCommand {
    pub(super) fn prepare(&self, session: &Session, actor: Actor) -> Result<ModelPrepared, String> {
        let revision = session.revision();
        match self {
            Self::Members { requests, group } => {
                model::prepare_members(session, revision, actor, requests, group.as_deref())
            }
            Self::EditMember { feature, member } => {
                model::prepare_member_edit(session, revision, actor, *feature, member)
            }
            Self::Weld { existing, weld } => {
                let prepared = match existing {
                    Some(id) => model::prepare_weld_edit(session, revision, actor, *id, weld),
                    None => model::prepare_weld(session, revision, actor, weld).map(|(_, p)| p),
                }
                .map_err(|e| e.to_string())?;
                return Ok(ModelPrepared {
                    prepared,
                    outputs: vec![],
                });
            }
            Self::ScheduleOrder { order } => {
                let prepared = model::prepare_weld_schedule_order(session, revision, actor, order)
                    .map_err(|e| e.to_string())?;
                return Ok(ModelPrepared {
                    prepared,
                    outputs: vec![],
                });
            }
            Self::Connection {
                existing,
                name,
                connection,
            } => {
                let prepared = match existing {
                    Some(id) => {
                        model::prepare_connection_edit(session, revision, actor, *id, connection)
                    }
                    None => model::prepare_connection(session, revision, actor, name, connection)
                        .map(|(_, p)| p),
                }
                .map_err(|e| e.to_string())?;
                let document = session.document();
                let old = existing
                    .and_then(|id| model::read_connection(document, id).ok())
                    .map(|connection| connection.members);
                let outputs = member_outputs(
                    document,
                    connection
                        .members
                        .into_iter()
                        .chain(old.into_iter().flatten()),
                );
                return Ok(ModelPrepared { prepared, outputs });
            }
            Self::Connections(connections) => {
                let prepared = model::prepare_connections(session, revision, actor, connections)
                    .map_err(|error| error.to_string())?;
                let outputs = member_outputs(
                    session.document(),
                    connections
                        .iter()
                        .flat_map(|(_, connection)| connection.members),
                );
                return Ok(ModelPrepared { prepared, outputs });
            }
        }
        .map_err(|e| e.to_string())
    }
    /// Member edits keep their feature.
    pub fn edit_id(&self) -> Option<EntityId> {
        match self {
            Self::EditMember { feature, .. } => Some(*feature),
            _ => None,
        }
    }
    pub(super) fn edits_members(&self) -> bool {
        matches!(self, Self::Connection { .. } | Self::Connections(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PathKind {
    Sketch,
    Points,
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
/// Profile stock entries: (stock, plain description). The stock's own name
/// is secondary text in the dropdown rows (CAD-434).
fn profile_stocks(document: &Document, batten: bool) -> Vec<(EntityId, String)> {
    profile_stock_specs(document, batten)
        .into_iter()
        .map(|(id, spec, name)| (id, materials::profile_description(&spec).unwrap_or(name)))
        .collect()
}
/// Profile stock entries with their specification and name.
pub(super) fn profile_stock_specs(
    document: &Document,
    batten: bool,
) -> Vec<(EntityId, StockKind, String)> {
    document
        .entities()
        .filter_map(|e| match materials::read(e).ok().flatten() {
            Some(LibraryDefinition::Stock(s)) => match &s.specification {
                StockKind::Profile { shape, wall_mm, .. }
                    if !batten || (*shape == ProfileShape::Rectangular && wall_mm.is_none()) =>
                {
                    Some((e.id, s.specification.clone(), e.name.clone()))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}
fn sketches(document: &Document) -> Vec<(EntityId, String)> {
    document
        .entities()
        .filter(|e| matches!(e.data, EntityData::Sketch { .. }))
        .map(|e| (e.id, e.name.clone()))
        .collect()
}
fn combo(
    ui: &mut egui::Ui,
    id: &str,
    empty: &str,
    items: &[(EntityId, String)],
    value: &mut Option<EntityId>,
) -> bool {
    let selected = value
        .and_then(|v| items.iter().find(|(s, _)| *s == v))
        .map_or(empty.into(), |(_, n)| n.clone());
    let mut changed = false;
    controls::inspector_combo(ui, id)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (s, n) in items {
                changed |= ui.selectable_value(value, Some(*s), n).changed();
            }
        });
    changed
}

pub(super) struct WeldmentPanel {
    stamp: FormStamp,
    /// The member feature being edited.
    existing: Option<EntityId>,
    body: EntityId,
    name: String,
    stock: Option<EntityId>,
    path_kind: PathKind,
    sketch: Option<EntityId>,
    /// An edited member's path, kept unless it is a point pair.
    path: Option<MemberPath>,
    start: [DimensionField; 3],
    end: [DimensionField; 3],
    anchor: [AxisAnchor; 2],
    rotation: DimensionField,
    extend_start: DimensionField,
    extend_end: DimensionField,
    group: bool,
    error: Option<String>,
    batten: bool,
    placement: MemberPlacement,
    /// Callout ↔ field linking of the section and member schematic.
    link: DiagramLink,
}
impl WeldmentPanel {
    pub fn new(document: &Document, name: String) -> Self {
        let sketch = sketches(document).last().map(|s| s.0);
        Self {
            stamp: FormStamp::new(),
            existing: None,
            body: EntityId::new(),
            name,
            stock: profile_stocks(document, false).first().map(|s| s.0),
            path_kind: PathKind::Points,
            sketch,
            path: None,
            start: [field(0., "mm"), field(0., "mm"), field(0., "mm")],
            end: [field(1000., "mm"), field(0., "mm"), field(0., "mm")],
            anchor: [AxisAnchor::Center; 2],
            rotation: field(0., "deg"),
            extend_start: field(0., "mm"),
            extend_end: field(0., "mm"),
            group: true,
            error: None,
            batten: false,
            placement: MemberPlacement::default(),
            link: DiagramLink::default(),
        }
    }
    /// Open an applied member for editing in place.
    pub fn existing(document: &Document, feature: EntityId) -> Result<Self, String> {
        let member = model::read_member(document, feature).map_err(|e| e.to_string())?;
        let mut form = Self::new(document, String::new());
        form.existing = Some(feature);
        form.body = member.output.body;
        form.name = document
            .get(member.output.body)
            .map(|e| e.name.clone())
            .unwrap_or_default();
        form.stock = Some(member.stock);
        match &member.path {
            MemberPath::Points { start, end } => {
                form.path_kind = PathKind::Points;
                for i in 0..3 {
                    form.start[i] = of(&start[i], "mm")?;
                    form.end[i] = of(&end[i], "mm")?;
                }
            }
            MemberPath::SketchLine { sketch, .. } => {
                form.path_kind = PathKind::Sketch;
                form.sketch = Some(*sketch);
                form.path = Some(member.path.clone());
            }
            MemberPath::FrameMember { .. } => {
                return Err(
                    "This member belongs to a frame; its path, placement and joints are edited with the frame"
                        .into(),
                );
            }
        }
        form.anchor = member.anchor;
        if let Some(r) = &member.rotation {
            form.rotation = of(r, "deg")?;
        }
        if let Some(d) = &member.extend_start {
            form.extend_start = of(d, "mm")?;
        }
        if let Some(d) = &member.extend_end {
            form.extend_end = of(d, "mm")?;
        }
        Ok(form)
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub(super) fn select_stock(&mut self, id: EntityId) {
        self.stock = Some(id);
        self.stamp.changed();
        self.error = None;
    }
    pub fn batten(document: &Document, name: String) -> Self {
        let mut form = Self::new(document, name);
        form.batten = true;
        form.stock = profile_stocks(document, true).first().map(|s| s.0);
        form
    }
    pub fn is_batten(&self) -> bool {
        self.batten
    }
    pub fn label(&self) -> &'static str {
        if self.batten {
            "Batten"
        } else {
            "Tube / profile member"
        }
    }
    fn optional(field: &DimensionField, document: &Document) -> Result<Option<Dimension>, String> {
        let d = field.resolve(document)?;
        Ok((!matches!(d, Dimension::Literal { value, .. } if value == 0.)).then_some(d))
    }
    fn points_path(&self, document: &Document) -> Result<MemberPath, String> {
        let point = |fields: &[DimensionField; 3]| -> Result<[Dimension; 3], String> {
            Ok([
                fields[0].resolve(document)?,
                fields[1].resolve(document)?,
                fields[2].resolve(document)?,
            ])
        };
        Ok(MemberPath::Points {
            start: point(&self.start)?,
            end: point(&self.end)?,
        })
    }
    fn member(
        &self,
        document: &Document,
        stock: EntityId,
        path: MemberPath,
    ) -> Result<MemberDefinition, String> {
        Ok(MemberDefinition {
            output: BodyOutput { body: self.body },
            stock,
            path,
            anchor: self.anchor,
            rotation: Self::optional(&self.rotation, document)?,
            extend_start: Self::optional(&self.extend_start, document)?,
            extend_end: Self::optional(&self.extend_end, document)?,
        })
    }
    fn placement_pose(
        &self,
        document: &Document,
        parameters: &multicad_core::parameters::EvaluatedParameters,
    ) -> Result<(Pose, model::RigidPose), String> {
        let path = self.points_path(document)?;
        let placement = self
            .existing
            .map(|feature| model::panel_pose_after(document, parameters, self.body, feature))
            .transpose()
            .map_err(|error| error.to_string())?
            .unwrap_or_default();
        let segment = model::point_path(&path, parameters)
            .map_err(|error| error.to_string())?
            .expect("point-pair path");
        let roll_deg = self
            .rotation
            .resolve(document)?
            .value_in(multicad_core::parameters::Unit::Degree, Some(parameters))?;
        let local = Pose {
            points: [segment.start, segment.end],
            roll_deg,
            reference: None,
        };
        Ok((local.placed(placement), placement))
    }
    fn apply_placement(&mut self, before: Pose, after: Pose, placement: model::RigidPose) {
        // Keep the existing transform feature and untouched parameter links.
        // Endpoint edits change direction, but do not turn the stock around its path.
        let Ok(inverse) = placement.inverse() else {
            return;
        };
        let turned = self.placement.selection().endpoint().is_none();
        let before = before.placed(inverse);
        let after = after.placed(inverse);
        for (fields, (from, to)) in [&mut self.start, &mut self.end]
            .into_iter()
            .zip(before.points.into_iter().zip(after.points))
        {
            for (field, (before, after)) in fields.iter_mut().zip(from.into_iter().zip(to)) {
                if (before - after).abs() > 1e-8 {
                    field.set_exact_literal(after, "mm");
                }
            }
        }
        if turned && (before.roll_deg - after.roll_deg).abs() > 1e-8 {
            self.rotation.set_exact_literal(after.roll_deg, "deg");
        }
    }
    pub(super) fn placement_dragging(&self) -> bool {
        self.path_kind == PathKind::Points && self.placement.dragging()
    }
    pub(super) fn placement_active(&self) -> bool {
        self.path_kind == PathKind::Points && self.stock.is_some()
    }
    pub(super) fn placement_fit(
        &mut self,
        session: &Session,
        camera: crate::camera::Camera,
        rect: egui::Rect,
    ) -> Option<[[f64; 3]; 2]> {
        if !self.placement_active() {
            return None;
        }
        let (pose, _) = self
            .placement_pose(session.document(), session.parameters())
            .ok()?;
        self.placement.take_fit(pose, camera, rect)
    }
    pub(super) fn placement_viewport(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        input: &PlacementViewport<'_>,
        references: super::MemberPlacementReferences,
    ) -> (bool, bool) {
        let Some(stock) = self.stock.filter(|_| self.path_kind == PathKind::Points) else {
            return (false, false);
        };
        let document = session.document();
        let parameters = session.parameters();
        let Ok((pose, placement)) = self.placement_pose(document, parameters) else {
            return (false, false);
        };
        if let Ok(path) = self.points_path(document)
            && let Ok(member) = self.member(document, stock, path)
            && let Ok(Some(segment)) = model::point_path(&member.path, parameters)
            && let Ok(resolved) = model::resolve_member(document, parameters, &member, segment)
        {
            let resolved = resolved.transformed(placement);
            let start = resolved.start_offset_mm();
            super::member_placement::paint_section(
                ui,
                input,
                resolved.outline_world(start),
                resolved.outline_world(start + resolved.length_mm()),
            );
        }
        for pane in input.passive {
            self.placement.paint_passive_markers(
                &pane.painter,
                pane.rect,
                pane.camera,
                pose.points,
            );
        }
        let references = super::MemberPlacementReferences {
            excluded_part: self.existing.map(|_| self.body),
            ..references
        };
        match self
            .placement
            .viewport(ui, input, session, pose, references)
        {
            Ok(edit) => {
                if let Some(after) = edit.pose {
                    self.apply_placement(pose, after, placement);
                    self.stamp.changed();
                    self.error = None;
                    return (true, edit.owned);
                }
                (false, edit.owned)
            }
            Err(error) => {
                self.error = Some(error);
                (false, true)
            }
        }
    }
    pub fn request(&self, document: &Document, enabled: bool) -> Result<WeldmentCommand, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 1000 {
            return Err("Enter a name with 1–1000 bytes".into());
        }
        let stock = self.stock.ok_or(if self.batten {
            "Choose or create solid rectangular stock from the stock dropdown"
        } else {
            "Choose or create tube or profile stock from the stock dropdown"
        })?;
        if self.batten
            && !profile_stocks(document, true)
                .iter()
                .any(|(id, _)| *id == stock)
        {
            return Err("Batten requires solid rectangular profile stock; choose or repair its shared stock definition".into());
        }
        let template = self.member(
            document,
            stock,
            MemberPath::Points {
                start: [0.; 3].map(length),
                end: [1., 0., 0.].map(length),
            },
        )?;
        if let Some(feature) = self.existing {
            let path = match (&self.path, self.path_kind) {
                (Some(path), PathKind::Sketch) => path.clone(),
                _ => self.points_path(document)?,
            };
            return Ok(WeldmentCommand::EditMember {
                feature,
                member: Box::new(MemberDefinition { path, ..template }),
            });
        }
        let requests = match self.path_kind {
            PathKind::Sketch => {
                let sketch = self
                    .sketch
                    .ok_or("Choose the sketch holding the frame path")?;
                model::frame_member_requests(document, sketch, &self.name, &template)
                    .map_err(|e| e.to_string())?
            }
            PathKind::Points => vec![MemberRequest::new(
                self.name.clone(),
                MemberDefinition {
                    path: self.points_path(document)?,
                    ..template
                },
            )],
        };
        Ok(WeldmentCommand::Members {
            requests,
            group: (self.group && self.path_kind == PathKind::Sketch).then(|| self.name.clone()),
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
        let mut changed = false;
        crate::controls::inspector_tool_label(ui, self.label());
        ui.small(crate::localization::text(if self.existing.is_some() {
            "Edit this member. Its Part keeps its identity; a sketch-line member keeps following its line."
        } else if self.batten {
            "Place one batten between two points or create one batten per solid sketch line."
        } else {
            "Place one profile between two points or create one profile per solid sketch line."
        }));
        let caption = ui.label(crate::localization::text(
            if self.existing.is_some() || self.path_kind == PathKind::Points {
                "Name"
            } else {
                "Name prefix"
            },
        ));
        changed |= ui
            .add_enabled(
                self.existing.is_none(),
                crate::controls::inspector_text_edit(&mut self.name)
                    .desired_width(ui.available_width()),
            )
            .labelled_by(caption.id)
            .changed();
        let stocks = profile_stock_specs(document, self.batten);
        if self.batten && !stocks.is_empty() {
            ui.small(crate::localization::text(
                "Choose solid rectangular profile stock linked to your timber material.",
            ));
        }
        let kind = if self.batten {
            crate::materials::ToolStock::Batten
        } else {
            crate::materials::ToolStock::Profile
        };
        let (stock_label, choose_stock) = if self.batten {
            ("Batten stock", "Choose batten stock")
        } else {
            ("Profile stock", "Choose profile stock")
        };
        ui.label(crate::localization::text(stock_label));
        let create = if stocks.is_empty() {
            kind.show_empty_state(ui)
        } else {
            let selected = self
                .stock
                .and_then(|id| stocks.iter().find(|(stock, ..)| *stock == id))
                .map_or(crate::localization::text(choose_stock), |(_, _, name)| name);
            controls::inspector_combo(ui, "weld-stock")
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    ui.set_min_width(260.);
                    for (id, spec, name) in stocks {
                        let selected = self.stock == Some(id);
                        if crate::materials::profile_picker::stock_row(ui, selected, &spec, &name)
                            .clicked()
                            && !selected
                        {
                            self.stock = Some(id);
                            changed = true;
                        }
                    }
                    ui.button(kind.label()).clicked()
                })
                .inner
                .unwrap_or(false)
        };
        if create {
            return Some(ModelEvent::CreateStock(kind));
        }
        let mut world_fields = false;
        if self.path_kind == PathKind::Points
            && let Ok(parameters) = multicad_core::parameters::evaluate(document)
            && let Ok((pose, placement)) = self.placement_pose(document, &parameters)
        {
            world_fields = placement != model::RigidPose::default();
            if let Some(after) = self.placement.show(ui, pose, world_fields) {
                self.apply_placement(pose, after, placement);
                changed = true;
            }
        }
        if !world_fields && self.path_kind == PathKind::Points && self.placement.use_point_fields()
        {
            changed |= self.show_points(ui);
        }
        self.paint_diagram(ui, document);
        ui.separator();
        let sketch_path = self.existing.is_some() && self.path.is_some();
        if self.existing.is_none() {
            ui.horizontal(|ui| {
                changed |= ui
                    .radio_value(
                        &mut self.path_kind,
                        PathKind::Sketch,
                        crate::localization::text("Sketch lines"),
                    )
                    .changed();
                changed |= ui
                    .radio_value(
                        &mut self.path_kind,
                        PathKind::Points,
                        crate::localization::text("Two points"),
                    )
                    .changed();
            });
        }
        match self.path_kind {
            PathKind::Sketch if sketch_path => {
                ui.small(crate::localization::text(
                    "Follows its sketch line; edit the sketch to move it.",
                ));
            }
            PathKind::Sketch => {
                changed |= combo(
                    ui,
                    "weld-sketch",
                    "Choose a sketch",
                    &sketches(document),
                    &mut self.sketch,
                );
                if let Some(sketch) = self.sketch {
                    match model::sketch_path_lines(document, sketch) {
                        Ok(lines) => {
                            ui.small(if self.batten {
                                crate::localization::localized_format!(
                                    "{} solid lines become battens",
                                    "Kanthölzer aus durchgezogenen Linien: {}",
                                    lines.len()
                                )
                            } else {
                                crate::localization::localized_format!(
                                    "{} solid lines become members",
                                    "Durchgezogene Linien als Profile: {}",
                                    lines.len()
                                )
                            });
                        }
                        Err(e) => {
                            ui.colored_label(egui::Color32::LIGHT_RED, e.to_string());
                        }
                    }
                }
                changed |= ui
                    .checkbox(
                        &mut self.group,
                        crate::localization::text("Group the members under the prefix"),
                    )
                    .changed();
            }
            PathKind::Points => {}
        }
        ui.separator();
        changed |= self.show_section_placement(ui);
        ui.separator();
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
                    request: ModelRequest::Weldment(Box::new(request)),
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{
        commands::{Channel, Request},
        constraint_sketch::source::Source,
        document::Entity,
        materials::{ProfileShape, Stock, prepare_library},
        sketch::Datum,
    };
    use multicad_model::Compiler;

    fn session() -> (Session, EntityId) {
        let mut s = Session::new(Document::new("Weldment form").unwrap()).unwrap();
        let steel = Entity::new(
            "Steel",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [120, 124, 130, 255],
                section_hatch: None,
            },
        );
        let shs = LibraryDefinition::Stock(Stock {
            material: steel.id,
            paneling: None,
            specification: StockKind::Profile {
                designation: "SHS 30".into(),
                length_mm: 6000.,
                width_mm: 30.,
                height_mm: 30.,
                wall_mm: Some(2.),
                shape: ProfileShape::Rectangular,
                section: None,
                corner_radius_mm: None,
                web_mm: None,
                standard_size: None,
                saw_kerf_mm: None,
            },
        })
        .entity(EntityId::new(), "SHS 30")
        .unwrap();
        s.commit(prepare_library(&s, 0, Actor::local(Channel::Ui), &[steel, shs]).unwrap())
            .unwrap();
        let (sketch, edits) = Source::create(Datum::Xy, "Frame").unwrap();
        s.apply(Request {
            expected_revision: s.revision(),
            actor: Actor::local(Channel::Ui),
            label: "Sketch".into(),
            edits,
        })
        .unwrap();
        let mut source = Source::read(s.document(), sketch).unwrap().0;
        let a = source.add_point([0., 0.]);
        let b = source.add_point([500., 0.]);
        let c = source.add_point([500., 300.]);
        source.add_line(a, b);
        source.add_line(b, c);
        let edits = source.replace(s.document(), sketch).unwrap();
        s.apply(Request {
            expected_revision: s.revision(),
            actor: Actor::local(Channel::Ui),
            label: "Path".into(),
            edits,
        })
        .unwrap();
        (s, sketch)
    }

    #[test]
    fn batten_requires_solid_rectangular_stock_and_keeps_the_shared_member_source() {
        let (mut session, _) = session();
        let before = session.document().clone();
        let empty = WeldmentPanel::batten(session.document(), "Timber".into());
        assert!(
            empty
                .request(session.document(), true)
                .unwrap_err()
                .contains("solid rectangular")
        );
        assert_eq!(session.document(), &before);
        assert!(
            !profile_stocks(session.document(), false).is_empty(),
            "Generic member still offers hollow stock"
        );
        let material = Entity::new(
            "Timber",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [160, 120, 80, 255],
                section_hatch: None,
            },
        );
        let stock = LibraryDefinition::Stock(Stock {
            material: material.id,
            paneling: None,
            specification: StockKind::Profile {
                designation: "20 × 40".into(),
                length_mm: 3000.,
                width_mm: 20.,
                height_mm: 40.,
                wall_mm: None,
                shape: ProfileShape::Rectangular,
                section: None,
                corner_radius_mm: None,
                web_mm: None,
                standard_size: None,
                saw_kerf_mm: None,
            },
        })
        .entity(EntityId::new(), "Timber 20 × 40")
        .unwrap();
        let stock_id = stock.id;
        session
            .commit(
                prepare_library(
                    &session,
                    session.revision(),
                    Actor::local(Channel::Ui),
                    &[material, stock],
                )
                .unwrap(),
            )
            .unwrap();
        let mut form = WeldmentPanel::batten(session.document(), "Timber".into());
        form.path_kind = PathKind::Points;
        let command = form.request(session.document(), true).unwrap();
        let WeldmentCommand::Members { requests, .. } = &command else {
            panic!("Canonical member request")
        };
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].member.stock, stock_id);
        let before = session.document().clone();
        let prepared = command
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(prepared.outputs.len(), 1);
        assert_eq!(
            session.document(),
            &before,
            "Preview preparation stays neutral"
        );
        form.stock = profile_stocks(session.document(), false)
            .into_iter()
            .find(|(id, _)| *id != stock_id)
            .map(|(id, _)| id);
        assert!(
            form.request(session.document(), true)
                .unwrap_err()
                .contains("requires solid rectangular")
        );
    }
    #[test]
    fn form_turns_sketch_lines_into_members_and_edits_one_in_place() {
        let (mut s, sketch) = session();
        let mut form = WeldmentPanel::new(s.document(), "Rail".into());
        assert_eq!(form.path_kind, PathKind::Points);
        assert_eq!(form.sketch, Some(sketch));
        form.path_kind = PathKind::Sketch;
        let command = form.request(s.document(), true).unwrap();
        assert_eq!(command.edit_id(), None);
        let prepared = command.prepare(&s, Actor::local(Channel::Ui)).unwrap();
        assert_eq!(prepared.outputs.len(), 2);
        let list = Compiler::default()
            .compile(prepared.prepared.document(), s.revision() + 1)
            .unwrap()
            .member_cut_list(prepared.prepared.document())
            .unwrap();
        let rail2 = list.iter().find(|r| r.name == "Rail 2").unwrap();
        assert!((rail2.length_mm - 300.).abs() < 1e-6);
        let feature = rail2.feature;
        s.commit(prepared.prepared).unwrap();

        let mut edit = WeldmentPanel::existing(s.document(), feature).unwrap();
        assert!(edit.path.is_some());
        edit.extend_end = field(15., "mm");
        edit.anchor = [AxisAnchor::Min, AxisAnchor::Center];
        let command = edit.request(s.document(), true).unwrap();
        assert_eq!(command.edit_id(), Some(feature));
        let prepared = command.prepare(&s, Actor::local(Channel::Ui)).unwrap();
        let list = Compiler::default()
            .compile(prepared.prepared.document(), s.revision() + 1)
            .unwrap()
            .member_cut_list(prepared.prepared.document())
            .unwrap();
        let rail2 = list.iter().find(|r| r.feature == feature).unwrap();
        assert!((rail2.length_mm - 315.).abs() < 1e-6);
        assert_eq!(rail2.anchor[0], AxisAnchor::Min);

        // Without stock the form says where to define it.
        let mut empty = WeldmentPanel::new(s.document(), "X".into());
        empty.stock = None;
        assert!(
            empty
                .request(s.document(), true)
                .unwrap_err()
                .contains("stock dropdown")
        );
    }
}

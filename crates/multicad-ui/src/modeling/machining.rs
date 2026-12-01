//! Machining inspector: cut a groove, rabbet, pocket, drilling, System 32
//! shelf-pin rows or a placed hardware pattern into panels, and drill battens.
//! Positions are face coordinates; the viewport places them on the visible
//! face and draws the axes, offsets and cuts. An applied
//! operation reopens with its targets fixed.
#[cfg(test)]
mod placement_tests;
mod viewport;
use super::{
    FormStamp, PreviewState,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
};
use crate::{controls, egui};
use multicad_core::{
    commands::{Actor, Session},
    document::{Document, EntityId},
    model::{
        self, MachiningDefinition, MachiningFace, MachiningKind, ModelPrepared, PanelAxis,
        PanelEdgeName, RowEdge, SYSTEM32_PITCH_MM, ShelfPinRow, length,
    },
};

/// The typed intent sent to native preview and Apply.
#[derive(Clone, Debug)]
pub struct MachiningCommand {
    pub existing: Option<EntityId>,
    pub name: String,
    pub machining: MachiningDefinition,
}
impl MachiningCommand {
    pub(super) fn prepare(&self, session: &Session, actor: Actor) -> Result<ModelPrepared, String> {
        let revision = session.revision();
        match self.existing {
            Some(id) => {
                model::prepare_machining_edit(session, revision, actor, id, &self.machining)
            }
            None => model::prepare_machining(session, revision, actor, &self.name, &self.machining),
        }
        .map(|p| p.model)
        .map_err(|e| e.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Groove,
    Rabbet,
    Pocket,
    Drill,
    ShelfPins,
    Hardware,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Top,
    Bottom,
    Edge,
    Inside,
}
/// The example System 32 settings the tool starts with: Ø5 × 10 mm blind
/// holes in rows 37 mm in from the front and rear edges, every 32 mm from
/// 100 mm above the bottom edge to 100 mm below the top edge. These are
/// editable project defaults, not a hardware compatibility claim.
pub(super) const SYSTEM32_DIAMETER_MM: f64 = 5.;
pub(super) const SYSTEM32_DEPTH_MM: f64 = 10.;
pub(super) const SYSTEM32_ROW_OFFSET_MM: f64 = 37.;
pub(super) const SYSTEM32_LIMIT_MM: f64 = 100.;
const EDGES: [(PanelEdgeName, &str); 4] = [
    (PanelEdgeName::UStart, "Length start"),
    (PanelEdgeName::UEnd, "Length end"),
    (PanelEdgeName::VStart, "Width start"),
    (PanelEdgeName::VEnd, "Width end"),
];

pub(super) struct MachiningPanel {
    stamp: FormStamp,
    existing: Option<EntityId>,
    name: String,
    kind: Kind,
    side: Side,
    edge: PanelEdgeName,
    targets: Vec<EntityId>,
    along: PanelAxis,
    offset: DimensionField,
    width: DimensionField,
    depth: DimensionField,
    through: bool,
    center: [DimensionField; 2],
    size: [DimensionField; 2],
    holes: String,
    initial_hole: bool,
    diameter: DimensionField,
    pattern: Option<EntityId>,
    at: [DimensionField; 2],
    turns: u8,
    pin_along: PanelAxis,
    pin_rows: Vec<(RowEdge, DimensionField)>,
    pitch: DimensionField,
    pin_start: DimensionField,
    pin_end: DimensionField,
    pin_count: Option<u32>,
    /// The shelf-pin row a viewport click moves.
    active_row: usize,
    /// The drilled hole a viewport click moves; none adds a hole.
    selected_hole: Option<usize>,
    /// Place features by clicking panel faces in the viewport.
    place: bool,
    suppressed: bool,
    hover: Option<super::panel_face::FaceHit>,
    /// Why the last viewport click was refused.
    pick_note: Option<String>,
    error: Option<String>,
}
fn field(v: f64) -> DimensionField {
    DimensionField::from_dimension(&length(v), "mm").expect("literal")
}
fn of(d: &multicad_core::constraint_sketch::Dimension) -> Result<DimensionField, String> {
    DimensionField::from_dimension(d, "mm")
}
fn text(d: &multicad_core::constraint_sketch::Dimension) -> String {
    match d {
        multicad_core::constraint_sketch::Dimension::Literal { value, .. } => value.to_string(),
        multicad_core::constraint_sketch::Dimension::Expression { expression } => {
            expression.text.clone()
        }
    }
}
impl MachiningPanel {
    pub fn new(name: String) -> Self {
        Self {
            stamp: FormStamp::new(),
            existing: None,
            name,
            kind: Kind::Groove,
            side: Side::Top,
            edge: PanelEdgeName::VStart,
            targets: vec![],
            along: PanelAxis::U,
            offset: field(20.),
            width: field(6.),
            depth: field(8.),
            through: false,
            center: [field(100.), field(100.)],
            size: [field(40.), field(30.)],
            holes: "100, 50".into(),
            initial_hole: true,
            diameter: field(5.),
            pattern: None,
            at: [field(100.), field(100.)],
            turns: 0,
            pin_along: PanelAxis::V,
            pin_rows: vec![
                (RowEdge::Start, field(SYSTEM32_ROW_OFFSET_MM)),
                (RowEdge::End, field(SYSTEM32_ROW_OFFSET_MM)),
            ],
            pitch: field(SYSTEM32_PITCH_MM),
            pin_start: field(SYSTEM32_LIMIT_MM),
            pin_end: field(SYSTEM32_LIMIT_MM),
            pin_count: None,
            active_row: 0,
            selected_hole: None,
            place: true,
            suppressed: false,
            hover: None,
            pick_note: None,
            error: None,
        }
    }
    /// The System 32 shelf-pin tool: rows on the inside faces of the chosen
    /// panels with the example settings above.
    pub fn preset(name: String, preset: crate::wood_navigation::Preset) -> Self {
        let mut form = Self::new(name);
        form.kind = match preset {
            crate::wood_navigation::Preset::Drill => Kind::Drill,
            crate::wood_navigation::Preset::Pocket => Kind::Pocket,
            _ => unreachable!("Machining presets are Drill or Pocket"),
        };
        form
    }
    pub fn system32(name: String) -> Self {
        let mut form = Self::new(name);
        form.kind = Kind::ShelfPins;
        form.side = Side::Inside;
        form.diameter = field(SYSTEM32_DIAMETER_MM);
        form.depth = field(SYSTEM32_DEPTH_MM);
        form
    }
    /// The panels the operation targets.
    pub fn target_parts(&self) -> &[EntityId] {
        &self.targets
    }
    fn has_batten_target(&self, document: &Document) -> bool {
        self.targets
            .iter()
            .any(|&part| model::member_feature(document, part).is_some())
    }
    fn clear_initial_batten_hole(&mut self, document: &Document) -> bool {
        if self.kind == Kind::Drill && self.initial_hole && self.has_batten_target(document) {
            self.holes.clear();
            self.initial_hole = false;
            return true;
        }
        false
    }
    /// Seed new-operation targets, for example from the current selection.
    pub fn with_targets(mut self, targets: Vec<EntityId>) -> Self {
        if self.existing.is_none() {
            self.targets = targets;
        }
        self
    }
    /// Open the operation that owns an applied machining cut.
    pub fn existing(document: &Document, cut: EntityId) -> Result<Self, String> {
        let cut = model::read_machining_cut(document, cut).map_err(|e| e.to_string())?;
        let op = model::read_machining(document, cut.operation).map_err(|e| e.to_string())?;
        let mut form = Self::new(
            document
                .get(cut.operation)
                .map(|e| e.name.clone())
                .unwrap_or_default(),
        );
        form.existing = Some(cut.operation);
        form.targets = op.targets.clone();
        form.initial_hole = false;
        form.suppressed = op.suppressed;
        (form.side, form.edge) = match op.face {
            MachiningFace::Top => (Side::Top, form.edge),
            MachiningFace::Bottom => (Side::Bottom, form.edge),
            MachiningFace::Edge { edge } => (Side::Edge, edge),
            MachiningFace::Inside => (Side::Inside, form.edge),
        };
        match &op.kind {
            MachiningKind::CabinetShelfPins => {
                return Err("Edit generated shelf supports through the Cabinet inspector".into());
            }
            MachiningKind::Groove {
                along,
                offset,
                width,
                depth,
            } => {
                form.kind = Kind::Groove;
                form.along = *along;
                (form.offset, form.width, form.depth) = (of(offset)?, of(width)?, of(depth)?);
            }
            MachiningKind::Rabbet { edge, width, depth } => {
                form.kind = Kind::Rabbet;
                form.edge = *edge;
                (form.width, form.depth) = (of(width)?, of(depth)?);
            }
            MachiningKind::Pocket {
                center,
                size,
                depth,
            } => {
                form.kind = Kind::Pocket;
                form.center = [of(&center[0])?, of(&center[1])?];
                form.size = [of(&size[0])?, of(&size[1])?];
                form.depth = of(depth)?;
            }
            MachiningKind::Drill {
                holes,
                diameter,
                depth,
            } => {
                form.kind = Kind::Drill;
                form.holes = holes
                    .iter()
                    .map(|[u, v]| format!("{}, {}", text(u), text(v)))
                    .collect::<Vec<_>>()
                    .join("\n");
                form.diameter = of(diameter)?;
                form.through = depth.is_none();
                if let Some(d) = depth {
                    form.depth = of(d)?;
                }
            }
            MachiningKind::ShelfPins {
                along,
                rows,
                pitch,
                start,
                end,
                count,
                diameter,
                depth,
            } => {
                form.kind = Kind::ShelfPins;
                form.pin_along = *along;
                form.pin_rows = rows
                    .iter()
                    .map(|r| Ok((r.from, of(&r.offset)?)))
                    .collect::<Result<_, String>>()?;
                form.pitch = of(pitch)?;
                form.pin_start = of(start)?;
                form.pin_end = of(end)?;
                form.pin_count = *count;
                form.diameter = of(diameter)?;
                form.depth = of(depth)?;
            }
            MachiningKind::Hardware {
                pattern,
                at,
                quarter_turns,
            } => {
                form.kind = Kind::Hardware;
                form.pattern = Some(*pattern);
                form.at = [of(&at[0])?, of(&at[1])?];
                form.turns = *quarter_turns;
            }
        }
        Ok(form)
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub fn wood_preset(&self) -> Option<crate::wood_navigation::Preset> {
        match self.kind {
            Kind::Drill => Some(crate::wood_navigation::Preset::Drill),
            Kind::Pocket => Some(crate::wood_navigation::Preset::Pocket),
            _ => None,
        }
    }
    pub fn label(&self) -> &'static str {
        if self.kind == Kind::ShelfPins {
            "System 32 shelf pins"
        } else {
            "Machining"
        }
    }
    fn hole_list(&self) -> Result<Vec<[multicad_core::constraint_sketch::Dimension; 2]>, String> {
        if self.holes.trim().is_empty() {
            return Err("Place a hole on a face or enter its coordinates".into());
        }
        self.holes
            .lines()
            .filter(|l| !l.trim().is_empty())
            .enumerate()
            .map(|(i, line)| {
                let invalid = || {
                    crate::localization::localized_format!(
                        "Hole line {} must be \"u, v\" in millimeters",
                        "Zeile {} der Bohrungsliste muss „u, v“ in Millimetern angeben.",
                        i + 1
                    )
                };
                let v: Vec<f64> = line
                    .split(',')
                    .map(|p| p.trim().parse::<f64>())
                    .collect::<Result<_, _>>()
                    .map_err(|_| invalid())?;
                match v.as_slice() {
                    [u, w] => Ok([length(*u), length(*w)]),
                    _ => Err(invalid()),
                }
            })
            .collect()
    }
    pub fn request(&self, document: &Document, enabled: bool) -> Result<MachiningCommand, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 1000 {
            return Err("Enter a name with 1–1000 bytes".into());
        }
        if self.targets.is_empty() {
            return Err(if self.kind == Kind::Drill {
                "Choose a target panel or batten".into()
            } else {
                "Choose at least one target panel".into()
            });
        }
        let r = |f: &DimensionField| f.resolve(document);
        let kind = match self.kind {
            Kind::Groove => MachiningKind::Groove {
                along: self.along,
                offset: r(&self.offset)?,
                width: r(&self.width)?,
                depth: r(&self.depth)?,
            },
            Kind::Rabbet => MachiningKind::Rabbet {
                edge: self.edge,
                width: r(&self.width)?,
                depth: r(&self.depth)?,
            },
            Kind::Pocket => MachiningKind::Pocket {
                center: [r(&self.center[0])?, r(&self.center[1])?],
                size: [r(&self.size[0])?, r(&self.size[1])?],
                depth: r(&self.depth)?,
            },
            Kind::Drill => MachiningKind::Drill {
                holes: self.hole_list()?,
                diameter: r(&self.diameter)?,
                depth: (!self.through).then(|| r(&self.depth)).transpose()?,
            },
            Kind::ShelfPins => MachiningKind::ShelfPins {
                along: self.pin_along,
                rows: self
                    .pin_rows
                    .iter()
                    .map(|(from, offset)| {
                        Ok(ShelfPinRow {
                            from: *from,
                            offset: r(offset)?,
                        })
                    })
                    .collect::<Result<_, String>>()?,
                pitch: r(&self.pitch)?,
                start: r(&self.pin_start)?,
                end: r(&self.pin_end)?,
                count: self.pin_count,
                diameter: r(&self.diameter)?,
                depth: r(&self.depth)?,
            },
            Kind::Hardware => MachiningKind::Hardware {
                pattern: self.pattern.ok_or("Choose a hardware pattern")?,
                at: [r(&self.at[0])?, r(&self.at[1])?],
                quarter_turns: self.turns,
            },
        };
        let face = match self.side {
            Side::Top => MachiningFace::Top,
            Side::Bottom => MachiningFace::Bottom,
            Side::Edge => MachiningFace::Edge { edge: self.edge },
            Side::Inside => MachiningFace::Inside,
        };
        Ok(MachiningCommand {
            existing: self.existing,
            name: self.name.clone(),
            machining: MachiningDefinition {
                generated_by: None,
                kind,
                face,
                targets: self.targets.clone(),
                suppressed: self.suppressed,
            },
        })
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_layout(ui);
        let document = session.document();
        let has_batten = self.has_batten_target(document);
        ui.strong(crate::localization::text(self.label()));
        ui.small(crate::localization::text(
            "Place features in face coordinates (u along the length, v along the width).",
        ));
        ui.checkbox(&mut self.place, crate::localization::text("Place on faces in the viewport"))
            .on_hover_text(crate::localization::text("Click a visible target face to place the feature. Values snap to whole millimeters and to face edges and center lines."));
        if let Some(note) = &self.pick_note {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(note),
            );
        }
        let mut changed = self.clear_initial_batten_hole(document);
        if self.existing.is_some() {
            changed |= ui
                .checkbox(
                    &mut self.suppressed,
                    crate::localization::text("Suppressed"),
                )
                .on_hover_text(crate::localization::text(
                    "Keep the operation and its cuts but remove no material",
                ))
                .changed();
        }
        ui.label(crate::localization::text("Name"));
        changed |= ui
            .add_enabled(
                self.existing.is_none(),
                egui::TextEdit::singleline(&mut self.name).desired_width(ui.available_width()),
            )
            .changed();
        ui.horizontal_wrapped(|ui| {
            for (kind, label) in [
                (Kind::Groove, "Groove"),
                (Kind::Rabbet, "Rabbet"),
                (Kind::Pocket, "Pocket"),
                (Kind::Drill, "Drill"),
                (Kind::ShelfPins, "System 32"),
                (Kind::Hardware, "Hardware"),
            ] {
                let language = crate::localization::current();
                let label = if kind == Kind::Hardware
                    && language == crate::localization::Language::German
                {
                    language.text("Hardware drilling pattern")
                } else {
                    language.text(label)
                };
                let radio = egui::RadioButton::new(kind == self.kind, label);
                if ui
                    .add_enabled(!has_batten || kind == Kind::Drill, radio)
                    .clicked()
                    && self.kind != kind
                {
                    self.kind = kind;
                    changed = true;
                }
            }
        });
        let drilling = matches!(self.kind, Kind::Drill | Kind::Hardware);
        if !drilling && self.side == Side::Edge {
            self.side = Side::Top;
        }
        ui.horizontal(|ui| {
            changed |= ui
                .radio_value(&mut self.side, Side::Top, crate::localization::text("Top face"))
                .changed();
            changed |= ui
                .radio_value(&mut self.side, Side::Bottom, crate::localization::text("Bottom face"))
                .changed();
            if !has_batten {
                changed |= ui
                    .radio_value(&mut self.side, Side::Inside, crate::localization::text("Inside"))
                    .on_hover_text(crate::localization::text("The top or bottom face that looks into the cabinet, chosen per panel: a left and a right side both take their inner face"))
                    .changed();
            }
            if drilling {
                changed |= ui.radio_value(&mut self.side, Side::Edge, crate::localization::text("Edge")).changed();
            }
        });
        if self.side == Side::Edge || self.kind == Kind::Rabbet {
            controls::inspector_combo(ui, "machining-edge")
                .selected_text(
                    EDGES
                        .iter()
                        .find(|(e, _)| *e == self.edge)
                        .map_or("", |e| crate::localization::text(e.1)),
                )
                .show_ui(ui, |ui| {
                    for (edge, label) in EDGES {
                        changed |= ui
                            .selectable_value(
                                &mut self.edge,
                                edge,
                                crate::localization::text(label),
                            )
                            .changed();
                    }
                });
            if self.side == Side::Edge {
                ui.small(crate::localization::text("On an edge, the first coordinate runs along the edge and the second up the thickness."));
            }
        }
        ui.separator();
        match self.kind {
            Kind::Groove => {
                ui.horizontal(|ui| {
                    changed |= ui
                        .radio_value(
                            &mut self.along,
                            PanelAxis::U,
                            crate::localization::text("Along length"),
                        )
                        .changed();
                    changed |= ui
                        .radio_value(
                            &mut self.along,
                            PanelAxis::V,
                            crate::localization::text("Along width"),
                        )
                        .changed();
                });
                changed |= self.offset.show(
                    ui,
                    crate::localization::text("Offset"),
                    crate::localization::text("From the start edge across the groove"),
                );
                changed |= self.width.show(
                    ui,
                    crate::localization::text("Width"),
                    crate::localization::text("Groove width"),
                );
                changed |= self.depth.show(
                    ui,
                    crate::localization::text("Depth"),
                    crate::localization::text("Blind depth into the face"),
                );
            }
            Kind::Rabbet => {
                changed |= self.width.show(
                    ui,
                    crate::localization::text("Width"),
                    crate::localization::text("Rabbet width in from the edge"),
                );
                changed |= self.depth.show(
                    ui,
                    crate::localization::text("Depth"),
                    crate::localization::text("Blind depth into the face"),
                );
            }
            Kind::Pocket => {
                changed |= self.center[0].show(
                    ui,
                    crate::localization::text("Center u"),
                    crate::localization::text("Pocket center along the length"),
                );
                changed |= self.center[1].show(
                    ui,
                    crate::localization::text("Center v"),
                    crate::localization::text("Pocket center along the width"),
                );
                changed |= self.size[0].show(
                    ui,
                    crate::localization::text("Length"),
                    crate::localization::text("Pocket size along u"),
                );
                changed |= self.size[1].show(
                    ui,
                    crate::localization::text("Width"),
                    crate::localization::text("Pocket size along v"),
                );
                changed |= self.depth.show(
                    ui,
                    crate::localization::text("Depth"),
                    crate::localization::text("Blind depth into the face"),
                );
            }
            Kind::Drill => {
                ui.label(crate::localization::text(
                    "Hole centers (u, v in mm, one per line)",
                ));
                let edited = ui
                    .add(
                        egui::TextEdit::multiline(&mut self.holes)
                            .desired_rows(3)
                            .desired_width(ui.available_width()),
                    )
                    .changed();
                changed |= edited;
                if edited {
                    self.initial_hole = false;
                }
                changed |= self.diameter.show(
                    ui,
                    crate::localization::text("Diameter"),
                    crate::localization::text("Hole diameter"),
                );
                changed |= ui
                    .checkbox(&mut self.through, crate::localization::text("Through"))
                    .changed();
                if !self.through {
                    changed |= self.depth.show(
                        ui,
                        crate::localization::text("Depth"),
                        crate::localization::text("Blind hole depth"),
                    );
                }
                changed |= self.show_selected_hole(ui);
            }
            Kind::ShelfPins => changed |= self.show_shelf_pins(ui, document),
            Kind::Hardware => {
                let patterns: Vec<_> = model::hardware_patterns(document)
                    .map(|e| (e.id, e.name.clone()))
                    .collect();
                if patterns.is_empty() {
                    ui.colored_label(egui::Color32::LIGHT_RED, crate::localization::text("No hardware patterns yet; create one with the MCP set_hardware_pattern tool."));
                }
                controls::inspector_combo(ui, "machining-pattern")
                    .selected_text(
                        self.pattern
                            .and_then(|p| patterns.iter().find(|(id, _)| *id == p))
                            .map_or_else(
                                || crate::localization::text("Choose a pattern").into(),
                                |(_, n)| n.clone(),
                            ),
                    )
                    .show_ui(ui, |ui| {
                        for (id, name) in &patterns {
                            changed |= ui
                                .selectable_value(&mut self.pattern, Some(*id), name)
                                .changed();
                        }
                    });
                changed |= self.at[0].show(
                    ui,
                    crate::localization::text("Position u"),
                    crate::localization::text("Pattern origin along the length"),
                );
                changed |= self.at[1].show(
                    ui,
                    crate::localization::text("Position v"),
                    crate::localization::text("Pattern origin along the width"),
                );
                changed |= crate::numeric_field::NumericField::new(
                    crate::localization::text("Quarter turns"),
                    "count",
                )
                .id(ui.make_persistent_id("machining-quarter-turns"))
                .value(ui, &mut self.turns, 0..=3)
                .input
                .changed();
            }
        }
        ui.separator();
        ui.strong(crate::localization::text(if self.kind == Kind::Drill {
            "Target panels and battens"
        } else {
            "Target panels"
        }));
        let panels = model::panels(document)
            .filter_map(|entity| model::read_panel(document, entity.id).ok())
            .filter(|panel| !matches!(panel.source, model::PanelSource::Profile { .. }))
            .map(|panel| panel.output.body);
        let battens = (self.kind == Kind::Drill)
            .then(|| model::members(document))
            .into_iter()
            .flatten()
            .filter_map(|entity| model::read_member(document, entity.id).ok())
            .map(|member| member.output.body)
            .filter(|&part| model::drill_target_box(document, session.parameters(), part).is_ok());
        for part in panels.chain(battens) {
            let name = document.get(part).map_or(String::new(), |e| e.name.clone());
            let mut on = self.targets.contains(&part);
            if ui
                .add_enabled(self.existing.is_none(), egui::Checkbox::new(&mut on, name))
                .changed()
            {
                if on {
                    self.targets.push(part);
                } else {
                    self.targets.retain(|t| *t != part);
                }
                changed = true;
            }
        }
        if self.has_batten_target(document) && self.side == Side::Inside {
            self.side = Side::Top;
            changed = true;
        }
        changed |= self.clear_initial_batten_hole(document);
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
                    request: ModelRequest::Machining(Box::new(request)),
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
    #[test]
    fn wood_drill_and_pocket_presets_retain_the_selected_panel_and_exact_intent() {
        use crate::wood_navigation::Preset;
        let (session, left, _) = crate::modeling::panel_fixture::carcass();
        for preset in [Preset::Drill, Preset::Pocket] {
            let form = super::MachiningPanel::preset("Cut".into(), preset).with_targets(vec![left]);
            let request = form.request(session.document(), true).unwrap();
            assert_eq!(request.machining.targets, [left]);
            match preset {
                Preset::Drill => assert!(matches!(
                    request.machining.kind,
                    multicad_core::model::MachiningKind::Drill { .. }
                )),
                Preset::Pocket => assert!(matches!(
                    request.machining.kind,
                    multicad_core::model::MachiningKind::Pocket { .. }
                )),
                _ => unreachable!(),
            }
            let empty = super::MachiningPanel::preset("Cut".into(), preset);
            assert!(
                empty
                    .request(session.document(), true)
                    .unwrap_err()
                    .contains("target panel")
            );
        }
    }
    use super::*;
    use multicad_core::{
        commands::{Actor, Channel},
        document::{Entity, EntityData},
        materials::{Grain, LibraryDefinition, Stock, StockKind, prepare_library},
        model::{
            BodyOutput, GrainAxis, PanelDefinition, PanelEdges, PanelPlane, PanelRequest,
            PanelSource,
        },
    };
    use multicad_model::Compiler;

    #[test]
    fn form_drills_through_and_reopens_with_its_targets() {
        let actor = || Actor::local(Channel::Ui);
        let mut s = Session::new(Document::new("Machining form").unwrap()).unwrap();
        let birch = Entity::new(
            "Birch",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [210, 180, 140, 255],
                section_hatch: None,
            },
        );
        let stock = LibraryDefinition::Stock(Stock {
            material: birch.id,
            specification: StockKind::Panel {
                thickness_mm: 18.,
                length_mm: 2500.,
                width_mm: 1250.,
                grain: Grain::None,
            },
        })
        .entity(EntityId::new(), "Ply 18")
        .unwrap();
        let stock_id = stock.id;
        s.commit(prepare_library(&s, 0, actor(), &[birch, stock]).unwrap())
            .unwrap();
        let request = PanelRequest::new(
            "Side",
            PanelDefinition {
                output: BodyOutput {
                    body: EntityId::new(),
                },
                source: PanelSource::Rectangle {
                    stock: stock_id,
                    plane: PanelPlane::Xy,
                    origin: [length(0.), length(0.), length(0.)],
                    length: length(600.),
                    width: length(400.),
                },
                grain: GrainAxis::U,
                edges: PanelEdges::default(),
                oversize: None,
            },
        );
        let p = model::prepare_panel(&s, s.revision(), actor(), &request).unwrap();
        s.commit(p.prepared).unwrap();
        let mut form = MachiningPanel::new("Cable".into());
        assert!(
            form.request(s.document(), true)
                .unwrap_err()
                .contains("target")
        );
        form.targets = vec![request.body];
        form.kind = Kind::Drill;
        form.holes = "300, 200\nfour, 1".into();
        assert!(
            form.request(s.document(), true)
                .unwrap_err()
                .contains("Hole line 2")
        );
        form.holes = "300, 200".into();
        form.through = true;
        form.diameter = field(20.);
        let prepared = form
            .request(s.document(), true)
            .unwrap()
            .prepare(&s, actor())
            .unwrap();
        let cut = prepared.outputs[0].feature;
        let model = Compiler::default()
            .compile(prepared.prepared.document(), 2)
            .unwrap();
        let v = model.solid(cut).unwrap().volume_mm3().unwrap();
        assert!((v - (600. * 400. * 18. - std::f64::consts::PI * 100. * 18.)).abs() < 1e-3);
        s.commit(prepared.prepared).unwrap();
        let edit = MachiningPanel::existing(s.document(), cut).unwrap();
        assert_eq!(edit.kind, Kind::Drill);
        assert!(edit.through);
        assert_eq!(edit.targets, vec![request.body]);
    }
}

//! Machining inspector: cut a groove, rabbet, pocket, drilling, System 32
//! shelf-pin rows or a placed hardware pattern into panels, and drill battens.
//! Positions are face coordinates; the viewport places them on the visible
//! face and draws the axes, offsets and cuts. An applied
//! operation reopens with its targets fixed.
mod drill_coordinates;
mod groove_coordinates;
#[cfg(test)]
mod placement_tests;
mod pocket_coordinates;
mod viewport;
use super::{
    FormStamp, PreviewState,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
};
use crate::{controls, egui, wood_navigation::Preset};
use drill_coordinates::{CoordinateEntry, Corner, DrillRow};
use groove_coordinates::{GrooveMode, GroovePlacement, Location as GrooveLocation};
use multicad_core::{
    commands::{Actor, Session},
    constraint_sketch::Dimension,
    document::{Document, EntityId},
    model::{
        self, DrillHole, MachiningDefinition, MachiningFace, MachiningKind, ModelPrepared,
        PanelAxis, PanelEdgeName, RowEdge, SYSTEM32_PITCH_MM, ShelfPinRow, length,
    },
    parameters::{EvaluatedParameters, Unit},
};
use pocket_coordinates::PocketCoordinates;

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
    StoppedGroove,
    Rabbet,
    Pocket,
    Drill,
    ElongatedHole,
    ShelfPins,
    Hardware,
}
impl Kind {
    fn family(self) -> Option<Preset> {
        match self {
            Self::Drill | Self::ShelfPins | Self::ElongatedHole => Some(Preset::Drill),
            Self::Groove | Self::StoppedGroove | Self::Rabbet => Some(Preset::Groove),
            Self::Pocket => Some(Preset::Pocket),
            Self::Hardware => None,
        }
    }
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

struct SavedGroovePoints {
    coordinates: [[f64; 2]; 2],
    dimensions: [[Dimension; 2]; 2],
}

pub(super) struct MachiningPanel {
    stamp: FormStamp,
    existing: Option<EntityId>,
    name: String,
    kind: Kind,
    family: Option<Preset>,
    side: Side,
    edge: PanelEdgeName,
    targets: Vec<EntityId>,
    along: PanelAxis,
    offset: DimensionField,
    width: DimensionField,
    depth: DimensionField,
    groove_stops: [bool; 2],
    groove_insets: [DimensionField; 2],
    groove_end_pick: Option<usize>,
    groove_face: Option<(EntityId, MachiningFace)>,
    groove_placement: GroovePlacement,
    saved_groove_points: Option<SavedGroovePoints>,
    /// Face and boundary are separate picks for a new rabbet.
    rabbet_face: Option<(EntityId, MachiningFace)>,
    rabbet_edge_ready: bool,
    through: bool,
    center: [DimensionField; 2],
    size: [DimensionField; 2],
    pocket_direction: DimensionField,
    pocket_radius: DimensionField,
    slot_size: [DimensionField; 2],
    slot_depth: DimensionField,
    slot_direction: DimensionField,
    holes: String,
    saved_drill_rows: Vec<(DrillRow, DrillHole)>,
    initial_hole: bool,
    coordinate_entry: CoordinateEntry,
    coordinate_face_locked: bool,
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
    pin_inferred_targets: Vec<EntityId>,
    before_shelf_pins_face: Option<Side>,
    pin_diameter: DimensionField,
    pin_depth: DimensionField,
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
fn angle_field(v: f64) -> DimensionField {
    DimensionField::from_dimension(&model::angle(v), "deg").expect("literal angle")
}
fn of(d: &multicad_core::constraint_sketch::Dimension) -> Result<DimensionField, String> {
    DimensionField::from_dimension(d, "mm")
}
impl MachiningPanel {
    pub fn new(name: String) -> Self {
        Self {
            stamp: FormStamp::new(),
            existing: None,
            name,
            kind: Kind::Groove,
            family: None,
            side: Side::Top,
            edge: PanelEdgeName::VStart,
            targets: vec![],
            along: PanelAxis::U,
            offset: field(20.),
            width: field(6.),
            depth: field(8.),
            groove_stops: [true, false],
            groove_insets: [field(20.), field(20.)],
            groove_end_pick: None,
            groove_face: None,
            groove_placement: Default::default(),
            saved_groove_points: None,
            rabbet_face: None,
            rabbet_edge_ready: false,
            through: false,
            center: [field(100.), field(100.)],
            size: [field(40.), field(30.)],
            pocket_direction: angle_field(0.),
            pocket_radius: field(0.),
            slot_size: [field(28.), field(8.)],
            slot_depth: field(5.),
            slot_direction: angle_field(0.),
            holes: "100, 50".into(),
            saved_drill_rows: Vec::new(),
            initial_hole: true,
            coordinate_entry: Default::default(),
            coordinate_face_locked: false,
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
            pin_inferred_targets: vec![],
            before_shelf_pins_face: None,
            pin_diameter: field(SYSTEM32_DIAMETER_MM),
            pin_depth: field(SYSTEM32_DEPTH_MM),
            active_row: 0,
            selected_hole: None,
            place: true,
            suppressed: false,
            hover: None,
            pick_note: None,
            error: None,
        }
    }
    pub fn preset(name: String, preset: Preset) -> Self {
        let mut form = Self::new(name);
        form.kind = match preset {
            Preset::Drill => Kind::Drill,
            Preset::Groove => Kind::Groove,
            Preset::Pocket => Kind::Pocket,
            _ => unreachable!("Machining presets are Drill, Groove or Pocket"),
        };
        form.family = Some(preset);
        form
    }
    /// The System 32 shelf-pin tool: rows on the inside faces of the chosen panels.
    pub fn system32(name: String) -> Self {
        let mut form = Self::preset(name, Preset::Drill);
        form.kind = Kind::ShelfPins;
        form.side = Side::Inside;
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
            MachiningKind::StoppedGroove {
                along,
                offset,
                width,
                depth,
                start_inset,
                end_inset,
            } => {
                form.kind = Kind::StoppedGroove;
                if matches!(op.face, MachiningFace::Top | MachiningFace::Bottom)
                    && let [part] = op.targets.as_slice()
                {
                    form.groove_face = Some((*part, op.face));
                }
                form.along = *along;
                (form.offset, form.width, form.depth) = (of(offset)?, of(width)?, of(depth)?);
                for (i, inset) in [start_inset, end_inset].into_iter().enumerate() {
                    form.groove_stops[i] = inset.is_some();
                    if let Some(inset) = inset {
                        form.groove_insets[i] = of(inset)?;
                    }
                }
            }
            MachiningKind::PositionedGroove {
                start,
                end,
                width,
                depth,
            } => {
                form.kind = Kind::Groove;
                form.groove_placement.mode = GrooveMode::Points;
                let parameters = multicad_core::parameters::evaluate(document)
                    .map_err(|error| error.to_string())?;
                let mm =
                    |dimension: &Dimension| dimension.value_in(Unit::Millimeter, Some(&parameters));
                let points = [
                    [mm(&start[0])?, mm(&start[1])?],
                    [mm(&end[0])?, mm(&end[1])?],
                ];
                form.groove_placement.points = Some(points);
                form.saved_groove_points = Some(SavedGroovePoints {
                    coordinates: points,
                    dimensions: [start.clone(), end.clone()],
                });
                (form.width, form.depth) = (of(width)?, of(depth)?);
            }
            MachiningKind::Rabbet { edge, width, depth } => {
                form.kind = Kind::Rabbet;
                form.edge = *edge;
                form.rabbet_edge_ready = true;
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
            MachiningKind::PositionedPocket {
                center,
                size,
                direction,
                radius,
                depth,
            } => {
                form.kind = Kind::Pocket;
                form.center = [of(&center[0])?, of(&center[1])?];
                form.size = [of(&size[0])?, of(&size[1])?];
                form.depth = of(depth)?;
                form.pocket_direction = DimensionField::from_dimension(direction, "deg")?;
                if let Some(radius) = radius {
                    form.pocket_radius = of(radius)?;
                }
            }
            MachiningKind::Drill {
                holes,
                diameter,
                depth,
            } => form.load_drill_rows(
                document,
                holes.iter().map(|at| DrillHole {
                    at: at.clone(),
                    depth: None,
                    diameter: None,
                }),
                diameter,
                depth.as_ref(),
            )?,
            MachiningKind::DrillWithOverrides {
                holes,
                diameter,
                depth,
            } => form.load_drill_rows(document, holes.iter().cloned(), diameter, depth.as_ref())?,
            MachiningKind::ElongatedHole {
                center,
                length,
                width,
                depth,
                direction,
            } => {
                form.kind = Kind::ElongatedHole;
                form.center = [of(&center[0])?, of(&center[1])?];
                form.slot_size = [of(length)?, of(width)?];
                form.slot_depth = of(depth)?;
                form.slot_direction = DimensionField::from_dimension(direction, "deg")?;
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
                form.pin_diameter = of(diameter)?;
                form.pin_depth = of(depth)?;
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
        form.family = form.kind.family();
        Ok(form)
    }
    fn explicit_pin_targets(&self) -> Vec<EntityId> {
        self.targets
            .iter()
            .copied()
            .filter(|part| !self.pin_inferred_targets.contains(part))
            .collect()
    }

    pub(super) fn add_pin_partners(&mut self, document: &Document) {
        if self.existing.is_none() {
            let explicit = self.explicit_pin_targets();
            let expanded = super::panel_face::with_opposite_sides(document, explicit.clone());
            self.pin_inferred_targets = expanded
                .into_iter()
                .filter(|part| !explicit.contains(part))
                .collect();
            self.targets = explicit
                .into_iter()
                .chain(self.pin_inferred_targets.iter().copied())
                .collect();
        }
    }

    fn select_kind(&mut self, document: &Document, kind: Kind) {
        if kind == Kind::ShelfPins {
            self.before_shelf_pins_face = Some(self.side);
            self.side = Side::Inside;
            self.add_pin_partners(document);
        } else if self.kind == Kind::ShelfPins {
            self.side = self.before_shelf_pins_face.take().unwrap_or(Side::Top);
            self.targets = self.explicit_pin_targets();
            self.pin_inferred_targets.clear();
        }
        self.kind = kind;
        self.coordinate_face_locked = false;
        self.coordinate_entry = Default::default();
        self.groove_placement = Default::default();
        self.rabbet_face = None;
        self.rabbet_edge_ready = false;
        self.groove_end_pick = None;
        self.selected_hole = None;
        self.pick_note = None;
    }

    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub fn wood_preset(&self) -> Option<Preset> {
        self.family.or_else(|| self.kind.family())
    }
    pub fn label(&self) -> &'static str {
        if self.kind == Kind::ShelfPins {
            "System 32 shelf pins"
        } else {
            self.family.map_or("Machining", Preset::label)
        }
    }
    fn drill_rows(&self) -> Result<Vec<DrillRow>, String> {
        drill_coordinates::parse_list(&self.holes)
    }

    fn load_drill_rows(
        &mut self,
        document: &Document,
        holes: impl IntoIterator<Item = DrillHole>,
        diameter: &Dimension,
        depth: Option<&Dimension>,
    ) -> Result<(), String> {
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|error| error.to_string())?;
        let mm = |dimension: &Dimension| dimension.value_in(Unit::Millimeter, Some(&parameters));
        let mut rows = vec![];
        for hole in holes {
            let row = DrillRow {
                at: [mm(&hole.at[0])?, mm(&hole.at[1])?],
                depth: hole.depth.as_ref().map(mm).transpose()?,
                diameter: hole.diameter.as_ref().map(mm).transpose()?,
            };
            self.saved_drill_rows.push((row, hole));
            rows.push(row);
        }
        self.store_drill_rows(&rows);
        self.kind = Kind::Drill;
        self.diameter = of(diameter)?;
        self.through = depth.is_none();
        if let Some(depth) = depth {
            self.depth = of(depth)?;
        }
        Ok(())
    }

    fn store_drill_rows(&mut self, rows: &[DrillRow]) {
        self.initial_hole = false;
        self.holes = rows
            .iter()
            .map(|row| row.text())
            .collect::<Vec<_>>()
            .join("\n");
    }

    fn drill_kind(&self, document: &Document) -> Result<MachiningKind, String> {
        if !self.coordinate_entry.text.trim().is_empty() {
            return Err("Confirm the drill coordinates with Add centers".into());
        }
        let holes: Vec<_> = self
            .drill_rows()?
            .into_iter()
            .map(|row| {
                self.saved_drill_rows
                    .iter()
                    .find(|(saved, _)| *saved == row)
                    .map_or_else(
                        || DrillHole {
                            at: row.at.map(length),
                            diameter: row.diameter.map(length),
                            depth: row.depth.map(length),
                        },
                        |(_, source)| source.clone(),
                    )
            })
            .collect();
        if holes.is_empty() {
            return Err("Place a hole on a face or enter its coordinates".into());
        }
        let diameter = self.diameter.resolve(document)?;
        let depth = (!self.through)
            .then(|| self.depth.resolve(document))
            .transpose()?;
        if holes
            .iter()
            .any(|hole| hole.diameter.is_some() || hole.depth.is_some())
        {
            Ok(MachiningKind::DrillWithOverrides {
                holes,
                diameter,
                depth,
            })
        } else {
            Ok(MachiningKind::Drill {
                holes: holes.into_iter().map(|hole| hole.at).collect(),
                diameter,
                depth,
            })
        }
    }

    fn add_drill_coordinates(&mut self, document: &Document) -> Result<bool, String> {
        let entered = drill_coordinates::parse_entry(&self.coordinate_entry.text)?;
        if entered.is_empty() {
            return Ok(false);
        }
        let part = *self
            .targets
            .first()
            .ok_or("Choose a target panel or batten")?;
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|error| error.to_string())?;
        let target = model::drill_target_box(document, &parameters, part)
            .map_err(|error| error.to_string())?;
        let face = match self.side {
            Side::Bottom => MachiningFace::Bottom,
            Side::Edge => MachiningFace::Edge { edge: self.edge },
            Side::Top | Side::Inside => MachiningFace::Top,
        };
        let frame = model::panel_face_frame(&target, face);
        let mut rows = if self.initial_hole {
            Vec::new()
        } else {
            self.drill_rows()?
        };
        for mut row in entered {
            row.at = self.coordinate_entry.to_face(row.at, frame.size);
            if let Some(existing) = rows.iter_mut().find(|existing| {
                existing
                    .at
                    .into_iter()
                    .zip(row.at)
                    .all(|(a, b)| (a - b).abs() <= 1e-8)
            }) {
                existing.depth = row.depth.or(existing.depth);
                existing.diameter = row.diameter.or(existing.diameter);
            } else {
                rows.push(row);
            }
        }
        if rows.len() > model::MAX_HOLES {
            return Err(crate::localization::localized_format!(
                "A drill operation can have up to {} hole centers",
                "Eine Bohroperation kann bis zu {} Bohrungsmittelpunkte enthalten",
                model::MAX_HOLES
            ));
        }
        self.store_drill_rows(&rows);
        self.selected_hole = None;
        self.coordinate_entry.text.clear();
        self.coordinate_entry.error = None;
        Ok(true)
    }

    fn show_coordinate_entry(
        &mut self,
        ui: &mut egui::Ui,
        id: egui::Id,
        label: &'static str,
        hint: &'static str,
        action: &'static str,
    ) -> (bool, bool) {
        use crate::localization::text;
        let focused = ui.memory(|memory| memory.has_focus(id));
        let (switch_face, cycle_corner, confirm) = if focused {
            ui.input_mut(|input| {
                let mut actions = (false, false, false);
                input.events.retain(|event| {
                    let egui::Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } = event
                    else {
                        return true;
                    };
                    let action = match (*key, *modifiers) {
                        (egui::Key::Tab, egui::Modifiers::ALT) => &mut actions.0,
                        (egui::Key::Tab, egui::Modifiers::NONE) => &mut actions.1,
                        (egui::Key::Enter, egui::Modifiers::NONE) => &mut actions.2,
                        _ => return true,
                    };
                    *action = true;
                    false
                });
                actions
            })
        } else {
            (false, false, false)
        };
        if switch_face || cycle_corner {
            ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
            self.coordinate_key(switch_face);
        }
        let corner = ui.label(text("Reference corner"));
        controls::inspector_combo(ui, "machining-reference-corner")
            .selected_text(text(self.coordinate_entry.corner.label()))
            .show_ui(ui, |ui| {
                for corner in Corner::ALL {
                    ui.selectable_value(
                        &mut self.coordinate_entry.corner,
                        corner,
                        text(corner.label()),
                    );
                }
            })
            .response
            .labelled_by(corner.id)
            .on_hover_text(text(
                "Tab cycles corners. Option+Tab switches between the top and bottom faces.",
            ));
        let label = ui.label(text(label));
        let typed = ui
            .add(
                egui::TextEdit::multiline(&mut self.coordinate_entry.text)
                    .id(id)
                    .lock_focus(true)
                    .desired_rows(1)
                    .desired_width(controls::inspector_width(ui))
                    .hint_text(hint),
            )
            .labelled_by(label.id)
            .changed();
        if typed {
            self.coordinate_entry.error = None;
        }
        let add = ui
            .add_enabled(
                !self.coordinate_entry.text.trim().is_empty(),
                egui::Button::new(text(action)),
            )
            .clicked();
        (switch_face || typed, add || confirm)
    }

    fn show_coordinate_error(&self, ui: &mut egui::Ui) {
        if let Some(error) = &self.coordinate_entry.error {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
    }

    fn show_drill_coordinates(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let (mut changed, confirm) = self.show_coordinate_entry(
            ui,
            drill_coordinates::entry_id(),
            "Drill coordinates",
            "X;Y;Z10;D6, X;Y",
            "Add centers",
        );
        if confirm {
            match self.add_drill_coordinates(document) {
                Ok(added) => changed |= added,
                Err(error) => self.coordinate_entry.error = Some(error),
            }
        }
        self.show_coordinate_error(ui);
        changed
    }

    fn panel_face_size(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
    ) -> Result<[f64; 2], String> {
        let part = *self
            .targets
            .first()
            .ok_or("Choose at least one target panel")?;
        let target = model::machining_panel_box(document, parameters, part)
            .map_err(|error| error.to_string())?;
        Ok([target.length_mm, target.width_mm])
    }

    fn positioned_groove(&self, document: &Document) -> Result<MachiningKind, String> {
        if !self.coordinate_entry.text.trim().is_empty() {
            return Err("Confirm the groove coordinates with Add groove".into());
        }
        let width = self.width.resolve(document)?;
        let depth = self.depth.resolve(document)?;
        let points = match self.groove_placement.mode {
            GrooveMode::EdgeOffset => {
                let extent = self
                    .groove_placement
                    .edge_extent
                    .ok_or("Enter the groove offset and extent")?;
                let parameters = multicad_core::parameters::evaluate(document)
                    .map_err(|error| error.to_string())?;
                let width_mm = width.value_in(Unit::Millimeter, Some(&parameters))?;
                extent.points(
                    self.groove_placement.edge,
                    self.panel_face_size(document, &parameters)?,
                    width_mm,
                )
            }
            GrooveMode::Points => self
                .groove_placement
                .points
                .ok_or("Pick or enter both ends of the groove")?,
            GrooveMode::FaceDimensions => {
                unreachable!("face dimensions use the full groove definition")
            }
        };
        let [start, end] = self
            .saved_groove_points
            .as_ref()
            .filter(|saved| saved.coordinates == points)
            .map_or_else(
                || points.map(|point| point.map(length)),
                |saved| saved.dimensions.clone(),
            );
        Ok(MachiningKind::PositionedGroove {
            start,
            end,
            width,
            depth,
        })
    }

    fn confirm_groove_coordinates(&mut self, document: &Document) -> Result<bool, String> {
        if self.coordinate_entry.text.trim().is_empty() {
            return Ok(false);
        }
        if self.targets.is_empty() {
            return Err("Choose at least one target panel".into());
        }
        let mode = self.groove_placement.mode;
        let input = groove_coordinates::parse(
            &self.coordinate_entry.text,
            mode,
            self.coordinate_entry.corner,
            self.along,
        )
        .ok_or(match mode {
            GrooveMode::EdgeOffset => "Enter offset O and two of S, E and L. W and Z are optional.",
            _ => "Enter X and Y with L, or two pairs of X and Y. W and Z are optional.",
        })?;
        match input.location {
            GrooveLocation::Edge(extent) => self.groove_placement.edge_extent = Some(extent),
            GrooveLocation::Points(points) => {
                let parameters = multicad_core::parameters::evaluate(document)
                    .map_err(|error| error.to_string())?;
                let size = self.panel_face_size(document, &parameters)?;
                self.groove_placement.points =
                    Some(points.map(|point| self.coordinate_entry.to_face(point, size)));
            }
        }
        self.groove_placement.first_point = None;
        if let Some(width) = input.width {
            self.width = field(width);
        }
        if let Some(depth) = input.depth {
            self.depth = field(depth);
        }
        self.coordinate_entry.text.clear();
        self.coordinate_entry.error = None;
        Ok(true)
    }

    fn show_groove_placement(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        use crate::localization::text;
        let previous = self.groove_placement.mode;
        ui.label(text("Positioning"));
        ui.horizontal_wrapped(|ui| {
            for (mode, label) in [
                (GrooveMode::FaceDimensions, "Face dimensions"),
                (GrooveMode::EdgeOffset, "Edge offset"),
                (GrooveMode::Points, "Points"),
            ] {
                ui.radio_value(&mut self.groove_placement.mode, mode, text(label));
            }
        });
        let mode = self.groove_placement.mode;
        let mut changed = previous != mode;
        if changed {
            self.groove_placement.first_point = None;
            self.groove_face = None;
            self.coordinate_face_locked = false;
            self.coordinate_entry.text.clear();
            self.coordinate_entry.error = None;
            self.pick_note = None;
        }
        if mode == GrooveMode::FaceDimensions {
            return changed;
        }
        let hint = if mode == GrooveMode::EdgeOffset {
            let label = ui.label(text("Reference edge"));
            let previous = self.groove_placement.edge;
            let selected = EDGES
                .iter()
                .find(|(edge, _)| *edge == previous)
                .map_or("Reference edge", |(_, label)| *label);
            controls::inspector_combo(ui, "groove-reference-edge")
                .selected_text(text(selected))
                .show_ui(ui, |ui| {
                    for (edge, label) in EDGES {
                        ui.selectable_value(&mut self.groove_placement.edge, edge, text(label));
                    }
                })
                .response
                .labelled_by(label.id);
            if self.groove_placement.edge != previous {
                self.groove_placement.edge_extent = None;
                changed = true;
            }
            ui.small(text("O is the offset from the reference edge. Enter any two of S (start), E (end), and L (length). W sets width and Z sets depth."));
            "O40;S80;E320;Z4;W10"
        } else {
            ui.small(text("Pick two ends or enter two X and Y pairs. For one point and L (length), choose the direction below. W sets width and Z sets depth."));
            "X;Y;L150;Z4;W10"
        };
        let (edited, confirm) = self.show_coordinate_entry(
            ui,
            egui::Id::new("wood-groove-coordinate-entry"),
            "Groove coordinates",
            hint,
            "Add groove",
        );
        changed |= edited;
        if confirm {
            match self.confirm_groove_coordinates(document) {
                Ok(added) => changed |= added,
                Err(error) => self.coordinate_entry.error = Some(error),
            }
        }
        self.show_coordinate_error(ui);
        changed
    }

    fn pocket_kind(&self, document: &Document) -> Result<MachiningKind, String> {
        if !self.coordinate_entry.text.trim().is_empty() {
            return Err("Confirm the pocket coordinates with Set pocket".into());
        }
        let r = |field: &DimensionField| field.resolve(document);
        let center = [r(&self.center[0])?, r(&self.center[1])?];
        let size = [r(&self.size[0])?, r(&self.size[1])?];
        let depth = r(&self.depth)?;
        let direction = r(&self.pocket_direction)?;
        let radius = r(&self.pocket_radius)?;
        let zero = |dimension: &Dimension| matches!(dimension, Dimension::Literal { value, .. } if *value == 0.);
        let radius = (!zero(&radius)).then_some(radius);
        if zero(&direction) && radius.is_none() {
            Ok(MachiningKind::Pocket {
                center,
                size,
                depth,
            })
        } else {
            Ok(MachiningKind::PositionedPocket {
                center,
                size,
                direction,
                radius,
                depth,
            })
        }
    }

    fn confirm_pocket_coordinates(&mut self, document: &Document) -> Result<bool, String> {
        if self.coordinate_entry.text.trim().is_empty() {
            return Ok(false);
        }
        let input = PocketCoordinates::parse(&self.coordinate_entry.text)
            .ok_or("Enter one to three X and Y pairs. A sets angle, Z sets depth, and R sets corner radius.")?;
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|error| error.to_string())?;
        let face_size = self.panel_face_size(document, &parameters)?;
        let placement = input
            .placement(|point| self.coordinate_entry.to_face(point, face_size))
            .ok_or("The pocket points must define a rectangle with positive length and width")?;
        self.center = placement.center.map(field);
        if let Some(size) = placement.size {
            self.size = size.map(field);
        }
        if let Some(direction) = placement.angle_deg {
            self.pocket_direction = angle_field(direction);
        }
        if let Some(depth) = input.depth_mm {
            self.depth = field(depth);
        }
        if let Some(radius) = input.radius_mm {
            self.pocket_radius = field(radius);
        }
        self.coordinate_entry.text.clear();
        self.coordinate_entry.error = None;
        Ok(true)
    }

    fn show_pocket_coordinates(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        ui.small(crate::localization::text("Enter a center, two opposite corners, or two corners along one side and a point on the opposite side."));
        let (mut changed, confirm) = self.show_coordinate_entry(
            ui,
            egui::Id::new("wood-pocket-coordinate-entry"),
            "Pocket coordinates",
            "X;Y, X;Y;A30;Z5;R2",
            "Set pocket",
        );
        if confirm {
            match self.confirm_pocket_coordinates(document) {
                Ok(added) => changed |= added,
                Err(error) => self.coordinate_entry.error = Some(error),
            }
        }
        self.show_coordinate_error(ui);
        changed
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
        if self.kind == Kind::Rabbet && !self.rabbet_edge_ready {
            return Err("Pick the rabbet edge on the selected face".into());
        }
        if self.kind == Kind::StoppedGroove && !self.groove_stops.contains(&true) {
            return Err("Stop at least one end of the groove".into());
        }
        if self.groove_end_pick.is_some() {
            return Err("Pick a stopped end inside the face".into());
        }
        let r = |f: &DimensionField| f.resolve(document);
        let kind = match self.kind {
            Kind::Groove if self.groove_placement.mode != GrooveMode::FaceDimensions => {
                self.positioned_groove(document)?
            }
            Kind::Groove => MachiningKind::Groove {
                along: self.along,
                offset: r(&self.offset)?,
                width: r(&self.width)?,
                depth: r(&self.depth)?,
            },
            Kind::StoppedGroove => MachiningKind::StoppedGroove {
                along: self.along,
                offset: r(&self.offset)?,
                width: r(&self.width)?,
                depth: r(&self.depth)?,
                start_inset: self.groove_stops[0]
                    .then(|| r(&self.groove_insets[0]))
                    .transpose()?,
                end_inset: self.groove_stops[1]
                    .then(|| r(&self.groove_insets[1]))
                    .transpose()?,
            },
            Kind::Rabbet => MachiningKind::Rabbet {
                edge: self.edge,
                width: r(&self.width)?,
                depth: r(&self.depth)?,
            },
            Kind::Pocket => self.pocket_kind(document)?,
            Kind::Drill => self.drill_kind(document)?,
            Kind::ElongatedHole => MachiningKind::ElongatedHole {
                center: [r(&self.center[0])?, r(&self.center[1])?],
                length: r(&self.slot_size[0])?,
                width: r(&self.slot_size[1])?,
                depth: r(&self.slot_depth)?,
                direction: r(&self.slot_direction)?,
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
                diameter: r(&self.pin_diameter)?,
                depth: r(&self.pin_depth)?,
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
        crate::controls::inspector_tool_label(ui, self.label());
        if self.targets.is_empty()
            || (self.kind == Kind::StoppedGroove && self.groove_face.is_none())
        {
            controls::form_instruction(ui, "Choose a planar workpiece face in the viewport");
        } else if self.kind == Kind::Rabbet && self.rabbet_face.is_some() && !self.rabbet_edge_ready
        {
            controls::form_instruction(ui, "Pick the rabbet edge on the selected face");
        } else if self.groove_end_pick.is_some() {
            controls::form_instruction(ui, "Pick a stopped end inside the face");
        }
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
        let caption = ui.label(crate::localization::text("Name"));
        changed |= ui
            .add_enabled(
                self.existing.is_none(),
                crate::controls::inspector_text_edit(&mut self.name)
                    .desired_width(ui.available_width()),
            )
            .labelled_by(caption.id)
            .changed();
        let choices: &[(Kind, &str)] = match self.family {
            Some(Preset::Drill) => &[
                (Kind::Drill, "Round hole"),
                (Kind::ShelfPins, "System 32"),
                (Kind::ElongatedHole, "Elongated hole"),
            ],
            Some(Preset::Groove) => &[
                (Kind::Groove, "Groove"),
                (Kind::StoppedGroove, "Stopped groove"),
                (Kind::Rabbet, "Rabbet"),
            ],
            Some(Preset::Pocket) => &[],
            _ => &[
                (Kind::Groove, "Groove"),
                (Kind::StoppedGroove, "Stopped groove"),
                (Kind::Rabbet, "Rabbet"),
                (Kind::Pocket, "Pocket"),
                (Kind::Drill, "Drill"),
                (Kind::ShelfPins, "System 32"),
                (Kind::ElongatedHole, "Elongated hole"),
                (Kind::Hardware, "Hardware drilling pattern"),
            ],
        };
        if !choices.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for &(kind, label) in choices {
                    if ui
                        .add_enabled(
                            !has_batten || kind == Kind::Drill,
                            egui::RadioButton::new(
                                kind == self.kind,
                                crate::localization::text(label),
                            ),
                        )
                        .clicked()
                        && self.kind != kind
                    {
                        self.select_kind(document, kind);
                        changed = true;
                    }
                }
            });
        }
        let drilling = matches!(self.kind, Kind::Drill | Kind::Hardware);
        if !drilling && self.side == Side::Edge {
            self.side = Side::Top;
        }
        let previous_side = self.side;
        ui.horizontal_wrapped(|ui| {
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
        if previous_side != self.side && self.kind == Kind::Rabbet {
            self.rabbet_face = None;
            self.rabbet_edge_ready = false;
        }
        if previous_side != self.side {
            self.groove_face = None;
            self.groove_end_pick = None;
            if matches!(self.kind, Kind::Drill | Kind::Groove | Kind::Pocket) {
                self.coordinate_face_locked = matches!(self.side, Side::Top | Side::Bottom);
                self.groove_placement.first_point = None;
            }
        }
        if self.side == Side::Edge || self.kind == Kind::Rabbet {
            controls::inspector_combo(ui, "machining-edge")
                .selected_text(if self.kind == Kind::Rabbet && !self.rabbet_edge_ready {
                    crate::localization::text("Choose a rabbet edge")
                } else {
                    EDGES
                        .iter()
                        .find(|(edge, _)| *edge == self.edge)
                        .map_or("", |(_, label)| crate::localization::text(label))
                })
                .show_ui(ui, |ui| {
                    for (edge, label) in EDGES {
                        if ui
                            .selectable_label(
                                self.edge == edge
                                    && (self.kind != Kind::Rabbet || self.rabbet_edge_ready),
                                crate::localization::text(label),
                            )
                            .clicked()
                        {
                            changed |= self.edge != edge
                                || (self.kind == Kind::Rabbet && !self.rabbet_edge_ready);
                            self.edge = edge;
                            if self.kind == Kind::Rabbet {
                                self.rabbet_edge_ready = true;
                            }
                            ui.close();
                        }
                    }
                });
            if self.side == Side::Edge {
                ui.small(crate::localization::text("On an edge, the first coordinate runs along the edge and the second up the thickness."));
            }
        }
        ui.separator();
        match self.kind {
            Kind::Groove | Kind::StoppedGroove => {
                let positioned = if self.kind == Kind::Groove {
                    changed |= self.show_groove_placement(ui, document);
                    self.groove_placement.mode != GrooveMode::FaceDimensions
                } else {
                    false
                };
                if self.kind == Kind::Groove && !positioned {
                    ui.small(crate::localization::text(
                        "The groove is open at both ends. Depth is measured into the face.",
                    ));
                }
                if !positioned || self.groove_placement.mode == GrooveMode::Points {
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
                }
                if !positioned {
                    changed |= self.offset.show(
                        ui,
                        crate::localization::text("Offset"),
                        crate::localization::text("From the start edge across the groove"),
                    );
                }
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
                if self.kind == Kind::StoppedGroove {
                    for (i, (stop, inset)) in [
                        ("Stop before start edge", "Start edge setback"),
                        ("Stop before end edge", "End edge setback"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if ui
                            .checkbox(&mut self.groove_stops[i], crate::localization::text(stop))
                            .changed()
                        {
                            changed = true;
                            if !self.groove_stops[i] && self.groove_end_pick == Some(i) {
                                self.groove_end_pick = None;
                            }
                        }
                        if self.groove_stops[i] {
                            changed |= self.groove_insets[i].show(
                                ui,
                                inset,
                                "Distance inward from this edge along the groove",
                            );
                            let pick = if i == 0 {
                                "Pick start on face"
                            } else {
                                "Pick end on face"
                            };
                            if ui
                                .add_enabled(
                                    self.groove_face.is_some(),
                                    egui::Button::selectable(
                                        self.groove_end_pick == Some(i),
                                        crate::localization::text(pick),
                                    ),
                                )
                                .clicked()
                            {
                                self.groove_end_pick =
                                    (self.groove_end_pick != Some(i)).then_some(i);
                                changed = true;
                                if self.groove_end_pick.is_some() {
                                    self.place = true;
                                }
                            }
                        }
                    }
                }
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
                changed |= self.show_pocket_coordinates(ui, document);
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
                    crate::localization::text("Pocket size along its length axis"),
                );
                changed |= self.size[1].show(
                    ui,
                    crate::localization::text("Width"),
                    crate::localization::text("Pocket size across its length axis"),
                );
                changed |= self.pocket_direction.show(
                    ui,
                    crate::localization::text("Pocket angle"),
                    crate::localization::text(
                        "A sets the angle from the face length axis in degrees",
                    ),
                );
                changed |= self.pocket_radius.show(
                    ui,
                    crate::localization::text("Corner radius"),
                    crate::localization::text(
                        "R sets the corner radius. Use zero for sharp corners.",
                    ),
                );
                changed |= self.depth.show(
                    ui,
                    crate::localization::text("Depth"),
                    crate::localization::text("Blind depth into the face"),
                );
            }
            Kind::Drill => {
                changed |= self.show_drill_coordinates(ui, document);
                let label = ui.label(crate::localization::text("Hole centers"));
                let edited = ui
                    .add(
                        egui::TextEdit::multiline(&mut self.holes)
                            .desired_rows(3)
                            .desired_width(ui.available_width()),
                    )
                    .labelled_by(label.id)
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
            Kind::ElongatedHole => {
                changed |= self.center[0].show(ui, "Center u", "Center along the face length");
                changed |= self.center[1].show(ui, "Center v", "Center along the face width");
                changed |= self.slot_size[0].show(
                    ui,
                    "Length",
                    "Overall length including the rounded ends",
                );
                changed |= self.slot_size[1].show(ui, "Width", "Width of the elongated hole");
                changed |= self
                    .slot_depth
                    .show(ui, "Depth", "Blind depth into the face");
                changed |= self.slot_direction.show(
                    ui,
                    "Direction",
                    "Angle from the length axis toward the width axis",
                );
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
                    if self.kind == Kind::ShelfPins && self.side == Side::Inside {
                        self.add_pin_partners(document);
                    }
                } else {
                    self.targets.retain(|t| *t != part);
                    self.pin_inferred_targets.retain(|target| *target != part);
                    if self.kind == Kind::ShelfPins && !self.pin_inferred_targets.is_empty() {
                        let eligible = super::panel_face::with_opposite_sides(
                            document,
                            self.explicit_pin_targets(),
                        );
                        self.targets.retain(|target| eligible.contains(target));
                        self.pin_inferred_targets
                            .retain(|target| eligible.contains(target));
                    }
                    if self.groove_face.is_some_and(|(target, _)| target == part) {
                        self.groove_face = None;
                        self.groove_end_pick = None;
                    }
                    if self.rabbet_face.is_some_and(|(target, _)| target == part) {
                        self.rabbet_face = None;
                        self.rabbet_edge_ready = false;
                    }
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
            paneling: None,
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

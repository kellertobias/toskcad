//! Level inspector: define or edit levels, service envelopes and drawing
//! guides, and place slabs, pedestals and stairs on a level. Slabs and stairs
//! are features with one output Part; the others are reusable source entities.
use super::{
    FormStamp, PreviewState, TerminationViewport,
    diagram::DiagramLink,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
    guide_fields::GuideFields,
    outline::{OutlineEditor, OutlineKind, plan_targets},
};
use crate::{controls, egui};
mod ceiling;
mod level_placement;
mod linked;
mod paving;
mod pedestal;
mod roof;
mod stair_placement;
mod structural;
mod visual;
#[cfg(test)]
mod visual_tests;
use level_placement::LevelPlacement;
use multicad_core::{
    commands::{Actor, Session},
    constraint_sketch::Dimension,
    document::{Document, EntityData, EntityId},
    drawings::{self, GuideDefinition},
    model::{
        self, BodyOutput, EnvelopeDefinition, LevelDefinition, ModelPrepared, SlabDefinition,
        SlabKind, StairDefinition, StairForm, length,
    },
};
use pedestal::PedestalPanel;

/// What the panel creates or edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchitectureKind {
    Level,
    Slab,
    Paving,
    Ramp,
    Ceiling,
    Roof,
    CurtainWall,
    Pedestal,
    Beam,
    Column,
    Stair,
    Envelope,
    Guide,
    Plant,
    Equipment,
}
impl ArchitectureKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Level => "Level",
            Self::Slab => "Floor slab",
            Self::Paving => "Paved path",
            Self::Ramp => "Ramp",
            Self::Ceiling => "Ceiling",
            Self::Roof => "Roof",
            Self::CurtainWall => "Curtain wall",
            Self::Pedestal => "Pedestal",
            Self::Beam => "Beam",
            Self::Column => "Column",
            Self::Stair => "Stair",
            Self::Envelope => "Service envelope",
            Self::Guide => "Drawing guide",
            Self::Plant => "Planting",
            Self::Equipment => "Equipment",
        }
    }
}

/// Which line of a closed room a floor outline follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RoomBoundary {
    /// The wall faces inside the room.
    Inside,
    /// The drawn wall path, keeping its parameter expressions.
    Path,
    /// The outer wall faces.
    Outside,
}
impl RoomBoundary {
    const ALL: [Self; 3] = [Self::Inside, Self::Path, Self::Outside];
    fn label(self) -> &'static str {
        match self {
            Self::Inside => "Inside faces",
            Self::Path => "Wall path",
            Self::Outside => "Outside faces",
        }
    }
}

/// The closed walls a floor outline can follow, by feature and name.
pub(super) fn rooms(document: &Document) -> Vec<(EntityId, String)> {
    model::walls(document)
        .filter(|e| model::read_wall(document, e.id).is_ok_and(|w| w.closed))
        .map(|e| (e.id, e.name.clone()))
        .collect()
}

/// The explicit boundary of exactly one closed room. Path keeps the authored
/// dimensions; face boundaries are the planned miter corners in millimeters.
pub(super) fn room_boundary(
    document: &Document,
    wall: EntityId,
    boundary: RoomBoundary,
) -> Result<Vec<[Dimension; 2]>, String> {
    let source = model::read_wall(document, wall).map_err(|e| e.to_string())?;
    if !source.closed {
        return Err("Choose a wall that is closed into a room".into());
    }
    if boundary == RoomBoundary::Path {
        return Ok(source.path);
    }
    let parameters = multicad_core::parameters::evaluate(document).map_err(|e| e.to_string())?;
    let wall = model::resolve_wall(document, &parameters, &source).map_err(|e| e.to_string())?;
    let plan = match boundary {
        RoomBoundary::Outside => wall.physical_plan(),
        _ => wall.plan(),
    }
    .map_err(|e| e.to_string())?;
    let points = match boundary {
        RoomBoundary::Outside => plan.outer.points,
        _ => plan
            .holes
            .into_iter()
            .next()
            .map(|hole| hole.points)
            .ok_or("The room has no inside boundary")?,
    };
    Ok(points
        .iter()
        .map(|p| [length(p[0]), length(p[1])])
        .collect())
}

/// The typed intent sent to native preview and Apply.
#[derive(Clone, Debug)]
pub enum ArchitectureCommand {
    CurtainWall {
        edit: Option<EntityId>,
        name: String,
        wall: Box<model::CurtainWall>,
    },
    Paving {
        edit: Option<EntityId>,
        name: String,
        path: Box<model::PavingDefinition>,
        material: Option<EntityId>,
    },
    Ceiling {
        edit: Option<EntityId>,
        name: String,
        ceiling: Box<model::CeilingDefinition>,
    },
    Roof {
        edit: Option<EntityId>,
        name: String,
        roof: model::RoofDefinition,
        construction: model::RoofConstruction,
    },
    Structural {
        edit: Option<EntityId>,
        name: String,
        member: model::StructuralMember,
        material: Option<EntityId>,
    },
    Plant(super::plant::PlantCommand),
    Equipment(super::equipment::EquipmentCommand),
    Level {
        existing: Option<EntityId>,
        name: String,
        value: LevelDefinition,
        copy_exterior: bool,
    },
    Envelope {
        existing: Option<EntityId>,
        name: String,
        value: EnvelopeDefinition,
    },
    Slab {
        edit: Option<EntityId>,
        name: String,
        slab: SlabDefinition,
    },
    Stair {
        edit: Option<EntityId>,
        name: String,
        stair: StairDefinition,
        copy_exterior: bool,
    },
    Guide {
        existing: Option<EntityId>,
        name: String,
        value: GuideDefinition,
        generate: bool,
    },
}
impl ArchitectureCommand {
    pub(super) fn prepare(&self, session: &Session, actor: Actor) -> Result<ModelPrepared, String> {
        let revision = session.revision();
        let source = |prepared| ModelPrepared {
            prepared,
            outputs: vec![],
        };
        match self {
            Self::CurtainWall { edit, name, wall } => {
                model::prepare_curtain_wall(session, revision, actor, *edit, name, wall)
            }
            Self::Paving {
                edit,
                name,
                path,
                material,
            } => model::prepare_paving(session, revision, actor, *edit, name, path, *material),
            Self::Ceiling {
                edit,
                name,
                ceiling,
            } => model::prepare_ceiling(session, revision, actor, *edit, name, ceiling),
            Self::Roof {
                edit,
                name,
                roof,
                construction,
            } => model::prepare_roof_construction(
                session,
                revision,
                actor,
                *edit,
                name,
                roof,
                construction,
            ),
            Self::Structural {
                edit,
                name,
                member,
                material,
            } => {
                model::prepare_structural(session, revision, actor, *edit, name, member, *material)
            }
            Self::Plant(command) => return command.prepare(session, actor),
            Self::Equipment(command) => return command.prepare(session, actor),
            Self::Level {
                existing: Some(id),
                value,
                ..
            } => model::prepare_level_edit(session, revision, actor, *id, value).map(source),
            Self::Level {
                existing: None,
                name,
                value,
                copy_exterior,
            } => model::prepare_level_with_exterior_walls(
                session,
                revision,
                actor,
                name,
                value,
                *copy_exterior,
            )
            .map(|(_, prepared)| prepared),
            Self::Envelope {
                existing: Some(id),
                value,
                ..
            } => model::prepare_envelope_edit(session, revision, actor, *id, value).map(source),
            Self::Envelope {
                existing: None,
                name,
                value,
            } => model::prepare_envelope(session, revision, actor, name, value)
                .map(|(_, p)| source(p)),
            Self::Slab {
                edit: Some(feature),
                slab,
                ..
            } => model::prepare_slab_edit(session, revision, actor, *feature, slab),
            Self::Slab {
                edit: None,
                name,
                slab,
            } => model::prepare_slab(session, revision, actor, name, slab, None),
            Self::Stair {
                edit: Some(feature),
                stair,
                copy_exterior,
                ..
            } => model::prepare_stair_edit_with_exterior_walls(
                session,
                revision,
                actor,
                *feature,
                stair,
                *copy_exterior,
            ),
            Self::Stair {
                edit: None,
                name,
                stair,
                copy_exterior,
            } => model::prepare_stair_with_exterior_walls(
                session,
                revision,
                actor,
                name,
                stair,
                None,
                *copy_exterior,
            ),
            Self::Guide {
                existing,
                name,
                value,
                generate,
            } => drawings::prepare_guide(
                session, revision, actor, *existing, name, value, *generate, None,
            )
            .map(|g| source(g.prepared)),
        }
        .map_err(|e| e.to_string())
    }
    /// The feature this command edits. Level and envelope edits change
    /// source entities, not features, so they run as ordinary transactions.
    pub fn edit_id(&self) -> Option<EntityId> {
        match self {
            Self::CurtainWall { edit, .. }
            | Self::Paving { edit, .. }
            | Self::Ceiling { edit, .. }
            | Self::Roof { edit, .. }
            | Self::Structural { edit, .. }
            | Self::Slab { edit, .. }
            | Self::Stair { edit, .. } => *edit,
            Self::Level { .. }
            | Self::Envelope { .. }
            | Self::Guide { .. }
            | Self::Plant(_)
            | Self::Equipment(_) => None,
        }
    }
}

pub(super) struct ArchitecturePanel {
    stamp: FormStamp,
    member: Option<structural::Fields>,
    kind: ArchitectureKind,
    plant: Option<super::plant::PlantPanel>,
    equipment: super::equipment::EquipmentPanel,
    /// The slab or stair feature being edited; its kind is then fixed.
    feature: Option<EntityId>,
    body: EntityId,
    name: String,
    /// Existing level or envelope to edit, or None for a new one.
    existing: Option<EntityId>,
    elevation: DimensionField,
    level_placement: Option<LevelPlacement>,
    height: DimensionField,
    paving: Option<paving::Fields>,
    ceiling: ceiling::Fields,
    roof_shape: model::RoofShape,
    roof_material: Option<EntityId>,
    covering_material: Option<EntityId>,
    covering_thickness: DimensionField,
    roof_pitch: DimensionField,
    roof_direction: DimensionField,
    slab_thickness: DimensionField,
    level: Option<EntityId>,
    copy_exterior_from: Option<EntityId>,
    outline: OutlineEditor,
    /// The one room whose boundary the outline was taken from, if any.
    room: Option<EntityId>,
    room_boundary: RoomBoundary,
    targets: Option<(u64, Vec<[f64; 2]>)>,
    override_thickness: bool,
    thickness: DimensionField,
    pedestal: PedestalPanel,
    /// Vertical-cutout holes of the edited slab, kept as they are; the
    /// vertical-cutout tool edits them.
    holes: Vec<model::SlabHole>,
    to_level: Option<EntityId>,
    to_pedestal: Option<EntityId>,
    stair_slab: bool,
    stair_thickness: DimensionField,
    automatic_stairwell: bool,
    form: StairForm,
    start: [f64; 2],
    direction_deg: f64,
    stair_base_mode: StairBaseMode,
    stair_placing: bool,
    /// Pointer hit before grid or wall snapping, until the direction is chosen.
    stair_start_pick: Option<[f64; 2]>,
    stair_corner_picked: bool,
    stair_enter: Option<stair_placement::StairEnter>,
    stair_snap: bool,
    stair_walls: Option<stair_placement::WallClearance>,
    width: DimensionField,
    risers: u32,
    going: DimensionField,
    target: Option<EntityId>,
    clearances: [DimensionField; 5],
    label: String,
    guide: GuideFields,
    error: Option<String>,
    /// Callout ↔ field linking of the slab, pedestal and stair schematics.
    link: DiagramLink,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum StairBaseMode {
    Select,
    Create,
    Created,
}
fn mm(value: f64) -> Result<DimensionField, String> {
    DimensionField::from_dimension(&length(value), "mm")
}
fn number(d: &Dimension) -> Result<f64, String> {
    match d {
        Dimension::Literal { value, .. } => Ok(*value),
        Dimension::Expression { expression } => Err(format!(
            "Stair start {} is an expression; edit it through the API",
            expression.text
        )),
    }
}
const CLEARANCES: [(&str, &str); 5] = [
    (
        "Front",
        "Clearance in front of the target (its local −Y side)",
    ),
    ("Back", "Clearance behind the target (its local +Y side)"),
    ("Left", "Clearance on the target's local −X side"),
    ("Right", "Clearance on the target's local +X side"),
    ("Top", "Clearance above the target"),
];
impl ArchitecturePanel {
    pub(super) fn level(
        document: &Document,
        name: String,
        existing: Option<EntityId>,
    ) -> Result<Self, String> {
        let mut panel = Self::new(document, name, ArchitectureKind::Level)?;
        panel.existing = existing;
        panel.level_placement = existing.is_none().then(LevelPlacement::default);
        panel.load_level(document)?;
        Ok(panel)
    }

    pub(super) fn picking_level_elevation(&self) -> bool {
        self.level_placement
            .as_ref()
            .is_some_and(LevelPlacement::picking)
    }
    pub(super) fn equipment_existing(
        document: &Document,
        record: EntityId,
        move_in_view: bool,
    ) -> Result<Self, String> {
        let mut panel = Self::equipment(document)?;
        panel.equipment = super::equipment::EquipmentPanel::existing(document, record)?;
        if move_in_view {
            panel.equipment.begin_move();
        }
        Ok(panel)
    }
    pub(super) fn equipment_kind(&self) -> Option<multicad_core::equipment::Kind> {
        match self.kind {
            ArchitectureKind::Equipment => self.equipment.preset_kind(),
            _ => None,
        }
    }
    pub(super) fn equipment_floor(&self) -> Option<EntityId> {
        match self.kind {
            ArchitectureKind::Equipment => self.equipment.floor(),
            _ => None,
        }
    }
    pub(super) fn seed_new_level(&mut self, document: &Document, level: Option<EntityId>) {
        if self.feature.is_some() || self.existing.is_some() {
            return;
        }
        self.level = if self.kind == ArchitectureKind::Stair {
            level.or(self.level)
        } else {
            level
        };
        self.equipment.seed_new_level(document, level);
    }
    pub fn new(document: &Document, name: String, kind: ArchitectureKind) -> Result<Self, String> {
        let level = model::levels(document).next().map(|e| e.id);
        Ok(Self {
            stamp: FormStamp::new(),
            member: structural::Fields::new(kind)?,
            plant: None,
            equipment: super::equipment::EquipmentPanel::new(document),
            kind,
            feature: None,
            body: EntityId::new(),
            name,
            existing: None,
            elevation: mm(0.)?,
            level_placement: None,
            height: mm(2750.)?,
            paving: (matches!(kind, ArchitectureKind::Paving | ArchitectureKind::Ramp))
                .then(|| paving::Fields::new(document, kind == ArchitectureKind::Ramp))
                .transpose()?,
            ceiling: ceiling::Fields::new()?,
            roof_shape: model::RoofShape::Single,
            roof_material: None,
            covering_material: None,
            covering_thickness: mm(20.)?,
            roof_pitch: DimensionField::from_dimension(&model::angle(0.), "deg")?,
            roof_direction: DimensionField::from_dimension(&model::angle(0.), "deg")?,
            slab_thickness: mm(model::DEFAULT_LEVEL_SLAB_THICKNESS_MM)?,
            level,
            copy_exterior_from: None,
            outline: if matches!(kind, ArchitectureKind::Paving | ArchitectureKind::Ramp) {
                let mut o = OutlineEditor::from_mm(OutlineKind::SitePath, &[], false);
                o.start_drawing();
                o
            } else {
                OutlineEditor::from_mm(
                    if kind == ArchitectureKind::Roof {
                        OutlineKind::RoofOutline
                    } else {
                        OutlineKind::SlabOutline
                    },
                    &[[0., 0.], [6000., 0.], [6000., 4000.], [0., 4000.]],
                    true,
                )
            },
            room: None,
            room_boundary: if matches!(kind, ArchitectureKind::Slab | ArchitectureKind::Roof) {
                RoomBoundary::Outside
            } else {
                RoomBoundary::Inside
            },
            targets: None,
            override_thickness: false,
            thickness: mm(200.)?,
            pedestal: PedestalPanel::new()?,
            holes: vec![],
            to_level: None,
            to_pedestal: None,
            stair_slab: true,
            stair_thickness: mm(150.)?,
            automatic_stairwell: kind == ArchitectureKind::Stair,
            form: StairForm::Straight,
            start: [0., 0.],
            direction_deg: 0.,
            stair_base_mode: StairBaseMode::Select,
            stair_placing: false,
            stair_start_pick: None,
            stair_corner_picked: false,
            stair_enter: None,
            stair_snap: true,
            stair_walls: None,
            width: mm(1000.)?,
            risers: 16,
            going: mm(270.)?,
            target: None,
            clearances: [mm(600.)?, mm(0.)?, mm(0.)?, mm(0.)?, mm(0.)?],
            label: String::new(),
            guide: GuideFields::new(document)?,
            error: None,
            link: DiagramLink::default(),
        })
    }
    /// Reopen an applied slab, pedestal or stair feature for editing.
    pub fn existing(document: &Document, feature: EntityId, name: String) -> Result<Self, String> {
        if let Ok(wall) = model::read_curtain_wall(document, feature) {
            let mut panel = Self::new(document, name, ArchitectureKind::CurtainWall)?;
            panel.feature = Some(feature);
            panel.body = wall.output.body;
            panel.level = wall.level;
            panel.member = Some(structural::Fields::existing_curtain(&wall)?);
            return Ok(panel);
        }
        if let Ok(source) = model::read_paving(document, feature) {
            let mut panel = Self::new(
                document,
                name,
                if source.kind == model::PavingKind::Ramp {
                    ArchitectureKind::Ramp
                } else {
                    ArchitectureKind::Paving
                },
            )?;
            panel.feature = Some(feature);
            panel.body = source.output.body;
            panel.outline = OutlineEditor::new(OutlineKind::SitePath, &source.route, false)?;
            panel.paving = Some(paving::Fields::existing(document, &source)?);
            return Ok(panel);
        }
        if let Ok(source) = model::read_ceiling(document, feature) {
            let mut panel = Self::new(document, name, ArchitectureKind::Ceiling)?;
            panel.feature = Some(feature);
            panel.body = source.output.body;
            panel.level = Some(source.level);
            panel.ceiling = ceiling::Fields::existing(source)?;
            return Ok(panel);
        }
        if let Ok(roof) = model::read_roof(document, feature) {
            let mut panel = Self::new(document, name, ArchitectureKind::Roof)?;
            panel.feature = Some(feature);
            panel.body = roof.output.body;
            if let Some(EntityData::Part { material, .. }) =
                document.get(panel.body).map(|e| &e.data)
            {
                panel.roof_material = *material;
            }
            panel.level = Some(roof.level);
            panel.outline = OutlineEditor::new(OutlineKind::RoofOutline, &roof.outline, true)?;
            panel.thickness = DimensionField::from_dimension(&roof.thickness, "mm")?;
            panel.elevation = DimensionField::from_dimension(&roof.offset, "mm")?;
            panel.roof_pitch = DimensionField::from_dimension(&roof.pitch, "deg")?;
            panel.roof_direction = DimensionField::from_dimension(&roof.direction, "deg")?;
            return Ok(panel);
        }
        if let Ok(member) = model::read_structural(document, feature) {
            let mut panel = Self::new(
                document,
                name,
                match member.kind {
                    model::StructuralKind::Beam { .. } => ArchitectureKind::Beam,
                    model::StructuralKind::Column { .. } => ArchitectureKind::Column,
                },
            )?;
            panel.feature = Some(feature);
            panel.body = member.output.body;
            panel.level = member.level;
            panel.member = Some(structural::Fields::existing(document, &member)?);
            return Ok(panel);
        }
        if let Ok(slab) = model::read_slab(document, feature) {
            if !slab.room_walls.is_empty() {
                return Err("Edit the boundary walls to change this automatic slab".into());
            }
            let kind = match slab.kind {
                SlabKind::Slab => ArchitectureKind::Slab,
                SlabKind::Pedestal => ArchitectureKind::Pedestal,
            };
            let mut panel = Self::new(document, name, kind)?;
            panel.feature = Some(feature);
            panel.body = slab.output.body;
            panel.level = Some(slab.level);
            panel.outline = OutlineEditor::new(OutlineKind::SlabOutline, &slab.outline, true)?;
            if kind == ArchitectureKind::Pedestal {
                panel.pedestal = PedestalPanel::reopen(&slab)?;
            }
            panel.override_thickness = slab.thickness.is_some();
            panel.holes = slab.holes.clone();
            if let Some(t) = &slab.thickness {
                panel.thickness = DimensionField::from_dimension(t, "mm")?;
            }
            return Ok(panel);
        }
        let stair = model::read_stair(document, feature).map_err(|e| e.to_string())?;
        let mut panel = Self::new(document, name, ArchitectureKind::Stair)?;
        panel.feature = Some(feature);
        panel.body = stair.output.body;
        panel.level = Some(stair.level);
        panel.to_level = stair.to_level;
        panel.to_pedestal = stair.to_pedestal;
        panel.automatic_stairwell = stair.automatic_stairwell || stair.to_pedestal.is_some();
        panel.form = stair.form;
        panel.start = [number(&stair.start[0])?, number(&stair.start[1])?];
        panel.direction_deg = stair.direction_deg;
        panel.width = DimensionField::from_dimension(&stair.width, "mm")?;
        panel.stair_slab = stair.slab_thickness.is_some();
        if let Some(t) = &stair.slab_thickness {
            panel.stair_thickness = DimensionField::from_dimension(t, "mm")?;
        }
        panel.risers = stair.risers;
        panel.going = DimensionField::from_dimension(&stair.going, "mm")?;
        Ok(panel)
    }
    pub fn planting(
        document: &Document,
        kind: multicad_core::plants::PlantKind,
    ) -> Result<Self, String> {
        let mut panel = Self::new(document, "Plant".into(), ArchitectureKind::Plant)?;
        panel.plant = Some(super::plant::PlantPanel::for_preset(document, kind)?);
        Ok(panel)
    }
    pub fn planting_existing(
        document: &Document,
        record: EntityId,
        move_in_view: bool,
    ) -> Result<Self, String> {
        let mut panel = Self::new(document, "Plant".into(), ArchitectureKind::Plant)?;
        let mut plant = super::plant::PlantPanel::existing(document, record)?;
        if move_in_view {
            plant.begin_move();
        }
        panel.plant = Some(plant);
        Ok(panel)
    }
    pub fn stairs(document: &Document, name: String) -> Result<Self, String> {
        let mut panel = Self::new(document, name, ArchitectureKind::Stair)?;
        panel.stair_placing = true;
        Ok(panel)
    }
    pub fn equipment_preset(
        document: &Document,
        kind: multicad_core::equipment::Kind,
    ) -> Result<Self, String> {
        let mut panel = Self::equipment(document)?;
        panel.equipment.select(kind);
        Ok(panel)
    }
    pub fn equipment(document: &Document) -> Result<Self, String> {
        Self::new(document, "Equipment".into(), ArchitectureKind::Equipment)
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub fn continue_after_apply(&mut self, document: &Document) -> bool {
        let keep = if self.stair_base_draft() {
            self.level = model::levels(document).next().map(|level| level.id);
            self.stair_base_mode = StairBaseMode::Created;
            self.stair_placing = !self.around_lift();
            self.level.is_some()
        } else {
            self.kind == ArchitectureKind::Equipment && self.equipment.repeat_after_apply(document)
        };
        if !keep {
            return false;
        }
        self.stamp.changed();
        self.error = None;
        true
    }
    pub(crate) fn inspector_title(&self) -> &'static str {
        if self.kind == ArchitectureKind::Equipment {
            return self.equipment.title();
        }
        if self.kind == ArchitectureKind::Level && self.existing.is_none() {
            return "Add Level";
        }
        self.label()
    }
    pub fn label(&self) -> &'static str {
        if let Some(plant) = &self.plant {
            plant.label()
        } else if self.stair_base_draft() {
            model::GROUND_FLOOR_NAME
        } else {
            self.kind.label()
        }
    }
    pub(super) fn planting_active(&self) -> bool {
        self.plant.is_some()
    }
    pub(crate) fn awaiting_plant_placement(&self) -> bool {
        self.plant
            .as_ref()
            .is_some_and(super::plant::PlantPanel::awaiting_placement)
    }
    fn stair_base_draft(&self) -> bool {
        self.stair_base_mode == StairBaseMode::Create
    }
    pub(super) fn stair_keeps_world_context(&self) -> bool {
        self.stair_base_mode == StairBaseMode::Created
    }
    fn load_level(&mut self, document: &Document) -> Result<(), String> {
        if let Some(id) = self.existing {
            let level = model::read_level(document, id).map_err(|e| e.to_string())?;
            self.elevation = DimensionField::from_dimension(&level.elevation, "mm")?;
            self.height = DimensionField::from_dimension(&level.height, "mm")?;
            self.slab_thickness = DimensionField::from_dimension(&level.slab_thickness, "mm")?;
        }
        Ok(())
    }
    fn load_envelope(&mut self, document: &Document) -> Result<(), String> {
        if let Some(id) = self.existing {
            let env = model::read_envelope(document, id).map_err(|e| e.to_string())?;
            self.target = Some(env.target);
            for (field, value) in self
                .clearances
                .iter_mut()
                .zip([&env.front, &env.back, &env.left, &env.right, &env.top])
            {
                *field = DimensionField::from_dimension(value, "mm")?;
            }
            self.label = env.label;
        }
        Ok(())
    }
    /// Replace the outline with the chosen room's boundary.
    fn use_room(&mut self, document: &Document) -> Result<(), String> {
        let wall = self
            .room
            .ok_or("Choose the room whose boundary the floor follows")?;
        let points = room_boundary(document, wall, self.room_boundary)?;
        self.outline.set_dimensions(&points, true)?;
        if self.level.is_none()
            && let Ok(source) = model::read_wall(document, wall)
            && source.level.is_some()
        {
            self.level = source.level;
        }
        Ok(())
    }
    fn plane_z(&self, document: &Document) -> f64 {
        if self.paving.is_some() {
            return model::ground(document)
                .ok()
                .flatten()
                .map_or(0., |(_, g)| g.elevation_mm);
        }
        multicad_core::parameters::evaluate(document)
            .ok()
            .and_then(|p| {
                self.level
                    .and_then(|l| model::resolve_level(document, &p, l).ok())
            })
            .map_or(0., |l| l.elevation_mm)
    }
    /// True while an architecture outline or placement gesture uses the plan.
    pub fn outlines(&self) -> bool {
        matches!(
            self.kind,
            ArchitectureKind::Beam
                | ArchitectureKind::Column
                | ArchitectureKind::CurtainWall
                | ArchitectureKind::Paving
                | ArchitectureKind::Ramp
                | ArchitectureKind::Ceiling
                | ArchitectureKind::Roof
                | ArchitectureKind::Slab
                | ArchitectureKind::Pedestal
                | ArchitectureKind::Plant
                | ArchitectureKind::Equipment
                | ArchitectureKind::Stair
        )
    }
    /// Draw and edit the outline on the plan; returns whether inputs changed.
    pub(super) fn outline_key(&mut self, key: super::outline::OutlineKey) -> Option<bool> {
        if !self.outlines() || self.member.is_some() || self.kind == ArchitectureKind::Ceiling {
            return None;
        }
        let changed = if self.kind == ArchitectureKind::Pedestal && !self.pedestal.draws_outline() {
            self.pedestal.key(key)?
        } else {
            self.outline.key(key)?
        };
        if changed {
            self.stamp.changed();
            self.error = None;
        }
        Some(changed)
    }
    pub(super) fn command_position(
        &mut self,
        session: &Session,
        point: [f64; 2],
        wall: bool,
    ) -> Result<(), String> {
        if self.kind == ArchitectureKind::Equipment {
            self.equipment.command_position(session, point, wall)?;
        } else if let Some(plant) = &mut self.plant
            && !wall
        {
            plant.position_at(point)?;
        } else {
            return Err("Start an equipment or plant preset first".into());
        }
        self.stamp.changed();
        self.error = None;
        Ok(())
    }
    pub(super) fn command_path(&mut self, points: &[[f64; 2]], closed: bool) -> Result<(), String> {
        if !(matches!(
            self.kind,
            ArchitectureKind::Paving
                | ArchitectureKind::Ramp
                | ArchitectureKind::Slab
                | ArchitectureKind::Roof
        ) || (self.kind == ArchitectureKind::Pedestal && self.pedestal.draws_outline()))
        {
            return Err("Choose a free plan outline before entering coordinates".into());
        }
        self.outline.command_path(points, closed)?;
        self.stamp.changed();
        self.error = None;
        Ok(())
    }
    pub(super) fn route_sketch_selection(&self) -> Option<(Option<EntityId>, &[EntityId])> {
        self.pedestal.sketch_selection()
    }
    pub(super) fn select_route_curve(&mut self, sketch: EntityId, curve: EntityId) -> bool {
        let changed = self.pedestal.select_curve(sketch, curve);
        if changed {
            self.stamp.changed();
            self.error = None;
        }
        changed
    }
    pub(super) fn select_outline(&mut self, sketch: EntityId, curves: Vec<EntityId>) -> bool {
        let changed = self.pedestal.select_outline(sketch, curves);
        if changed {
            self.stamp.changed();
            self.error = None;
        }
        changed
    }
    pub fn viewport(
        &mut self,
        document: &Document,
        revision: u64,
        parameters: &multicad_core::parameters::EvaluatedParameters,
        view: TerminationViewport<'_>,
    ) -> bool {
        if self.kind == ArchitectureKind::Ceiling {
            if self
                .ceiling
                .pick(document, revision, parameters, self.level, view)
            {
                self.stamp.changed();
                self.error = None;
                return true;
            }
            return false;
        }
        if let Some(placement) = &mut self.level_placement {
            return match placement.viewport(document, revision, parameters, view) {
                Ok(Some(elevation)) => {
                    self.elevation.set_exact_literal(elevation, "mm");
                    self.stamp.changed();
                    self.error = None;
                    true
                }
                Ok(None) => false,
                Err(error) => {
                    self.error = Some(error);
                    false
                }
            };
        }
        if self.kind == ArchitectureKind::Stair {
            return self.stair_viewport(document, revision, parameters, view);
        }
        if let Some(fields) = &mut self.member {
            let z = self
                .level
                .and_then(|id| model::resolve_level(document, parameters, id).ok())
                .map_or(0., |l| l.elevation_mm);
            let changed = fields.viewport(document, parameters, z, view);
            if changed {
                self.stamp.changed();
                self.error = None;
            }
            return changed;
        }
        if self.kind == ArchitectureKind::Equipment {
            let changed = self.equipment.viewport(document, view);
            if changed {
                self.stamp.changed();
                self.error = None;
            }
            return changed;
        }
        if let Some(plant) = &mut self.plant {
            let changed = plant.viewport(view);
            if changed {
                self.stamp.changed();
                self.error = None;
            }
            return changed;
        }
        if !self.outlines() {
            return false;
        }
        if self.kind == ArchitectureKind::Pedestal && !self.pedestal.draws_outline() {
            let z = self.plane_z(document);
            let changed = self.pedestal.place_center(document, parameters, z, &view);
            if changed {
                self.stamp.changed();
                self.error = None;
            }
            return changed;
        }
        if self.targets.as_ref().is_none_or(|(r, _)| *r != revision) {
            self.targets = Some((revision, plan_targets(document, self.feature).corners));
        }
        let targets = self
            .targets
            .as_ref()
            .map(|(_, t)| t.clone())
            .unwrap_or_default();
        let z = self.plane_z(document);
        // The chosen room's boundary is shown so its scope is explicit.
        if let Some(wall) = self.room
            && let Ok(points) = room_boundary(document, wall, self.room_boundary)
            && let Ok(parameters) = multicad_core::parameters::evaluate(document)
        {
            let screen: Vec<egui::Pos2> = points
                .iter()
                .filter_map(|[x, y]| {
                    let x = x
                        .value_in(
                            multicad_core::parameters::Unit::Millimeter,
                            Some(&parameters),
                        )
                        .ok()?;
                    let y = y
                        .value_in(
                            multicad_core::parameters::Unit::Millimeter,
                            Some(&parameters),
                        )
                        .ok()?;
                    let s = view
                        .camera
                        .project([x as f32, y as f32, z as f32], view.rect);
                    Some(egui::pos2(s[0], s[1]))
                })
                .collect();
            if screen.len() >= 3 {
                let mut closed = screen.clone();
                closed.push(screen[0]);
                view.painter.extend(egui::Shape::dashed_line(
                    &closed,
                    egui::Stroke::new(2., egui::Color32::from_rgb(110, 210, 120)),
                    10.,
                    5.,
                ));
            }
        }
        let changed = self.outline.viewport(document, &view, z, &targets);
        if self.kind == ArchitectureKind::Ramp && self.outline.drawing() && self.outline.len() == 2
        {
            self.outline.finish();
        }
        if changed {
            self.stamp.changed();
            self.error = None;
        }
        changed
    }
    fn around_lift(&self) -> bool {
        matches!(self.form, StairForm::AroundLift { .. })
    }
    fn stair(&self, document: &Document) -> Result<StairDefinition, String> {
        if let StairForm::AroundLift { lift, .. } = self.form
            && document.get(lift).is_none()
        {
            return Err(if multicad_core::equipment::lifts(document).is_empty() {
                "Add a lift in Architecture before linking a stair."
            } else {
                "Choose an existing lift."
            }
            .into());
        }
        Ok(StairDefinition {
            output: BodyOutput { body: self.body },
            level: self.level.ok_or("Choose the stair's base level")?,
            to_level: if self.to_pedestal.is_some() {
                None
            } else {
                self.to_level
            },
            to_pedestal: self.to_pedestal,
            slab_thickness: self
                .stair_slab
                .then(|| self.stair_thickness.resolve(document))
                .transpose()?,
            automatic_stairwell: self.automatic_stairwell && self.to_pedestal.is_none(),
            form: self.form,
            start: [length(self.start[0]), length(self.start[1])],
            direction_deg: self.direction_deg,
            width: self.width.resolve(document)?,
            risers: self.risers,
            going: self.going.resolve(document)?,
        })
    }
    fn level_definition(&self, document: &Document) -> Result<LevelDefinition, String> {
        if self.picking_level_elevation() {
            return Err("Click a wall in the viewport to use its elevation".into());
        }
        Ok(LevelDefinition {
            elevation: self.elevation.resolve(document)?,
            height: self.height.resolve(document)?,
            slab_thickness: self.slab_thickness.resolve(document)?,
        })
    }
    fn show_level_dimensions(&mut self, ui: &mut egui::Ui, show_elevation: bool) -> bool {
        let mut changed = show_elevation
            && self.elevation.show(
                ui,
                crate::localization::text("Elevation"),
                crate::localization::text("Finished floor height above Z = 0"),
            );
        if let Some(placement) = &mut self.level_placement {
            if changed {
                placement.cancel();
            }
            changed |= placement.show(ui);
        }
        changed |= self.height.show(
            ui,
            crate::localization::text("Floor-to-floor height"),
            crate::localization::text("Up to the next level"),
        );
        changed |= self.slab_thickness.show(
            ui,
            crate::localization::text("Slab thickness"),
            crate::localization::text(
                "Default thickness of floor slabs on this level, below the floor",
            ),
        );
        changed
    }

    fn show_copy_exterior_offer(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        parameters: &multicad_core::parameters::EvaluatedParameters,
        source: Option<EntityId>,
    ) -> bool {
        let source =
            source.filter(|&id| !model::exterior_walls(document, parameters, id).is_empty());
        let previous = self.copy_exterior_from;
        if let Some(level) = source.and_then(|id| document.get(id)) {
            let mut selected = previous == Some(level.id);
            ui.checkbox(
                &mut selected,
                crate::localization::localized_format!(
                    "Copy exterior walls from {}",
                    "Außenwände von {} übernehmen",
                    level.name,
                ),
            );
            self.copy_exterior_from = selected.then_some(level.id);
        } else {
            self.copy_exterior_from = None;
        }
        previous != self.copy_exterior_from
    }

    pub fn request(
        &self,
        document: &Document,
        enabled: bool,
    ) -> Result<ArchitectureCommand, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.stair_base_draft() {
            if model::levels(document).next().is_some() {
                return Err(
                    "A base level is now available. Return to the stair and choose its level"
                        .into(),
                );
            }
            let value = self.level_definition(document)?;
            let parameters =
                multicad_core::parameters::evaluate(document).map_err(|error| error.to_string())?;
            for dimension in [&value.height, &value.slab_thickness] {
                if dimension.value_in(
                    multicad_core::parameters::Unit::Millimeter,
                    Some(&parameters),
                )? <= 1e-3
                {
                    return Err("Floor-to-floor height and slab thickness must be positive".into());
                }
            }
            return Ok(ArchitectureCommand::Level {
                existing: None,
                name: model::GROUND_FLOOR_NAME.into(),
                value,
                copy_exterior: false,
            });
        }
        if self.kind == ArchitectureKind::Stair && self.stair_placing {
            self.level.ok_or("Choose a base level for the stair")?;
            return Err(self.stair_step().into());
        }
        if let Some(plant) = &self.plant {
            return plant.request(document).map(ArchitectureCommand::Plant);
        }
        if self.kind == ArchitectureKind::Equipment {
            return self
                .equipment
                .request(document)
                .map(ArchitectureCommand::Equipment);
        }
        let creates = match self.kind {
            ArchitectureKind::Level | ArchitectureKind::Envelope | ArchitectureKind::Guide => {
                self.existing.is_none()
            }
            _ => self.feature.is_none(),
        };
        if creates && (self.name.trim().is_empty() || self.name.len() > 1000) {
            return Err("Enter a name with 1–1000 bytes".into());
        }
        let name = self.name.clone();
        Ok(match self.kind {
            ArchitectureKind::CurtainWall => ArchitectureCommand::CurtainWall {
                edit: self.feature,
                name,
                wall: Box::new(
                    self.member
                        .as_ref()
                        .ok_or("Missing curtain wall")?
                        .curtain(document, self.body, self.level)?,
                ),
            },
            ArchitectureKind::Beam | ArchitectureKind::Column => {
                let fields = self.member.as_ref().ok_or("Missing building member")?;
                ArchitectureCommand::Structural {
                    edit: self.feature,
                    name,
                    member: fields.member(document, self.body, self.level)?,
                    material: fields.material,
                }
            }
            ArchitectureKind::Plant | ArchitectureKind::Equipment => unreachable!("handled above"),
            ArchitectureKind::Level => {
                let value = self.level_definition(document)?;
                let copy_exterior = self.existing.is_none()
                    && self.copy_exterior_from.is_some_and(|source| {
                        multicad_core::parameters::evaluate(document).is_ok_and(|parameters| {
                            model::level_below(document, &parameters, &value.elevation)
                                .is_ok_and(|level| level == Some(source))
                        })
                    });
                ArchitectureCommand::Level {
                    existing: self.existing,
                    name,
                    value,
                    copy_exterior,
                }
            }
            ArchitectureKind::Guide => ArchitectureCommand::Guide {
                existing: self.existing,
                name,
                value: self.guide.definition(document)?,
                generate: self.guide.generate,
            },
            ArchitectureKind::Envelope => {
                let [front, back, left, right, top] = &self.clearances;
                ArchitectureCommand::Envelope {
                    existing: self.existing,
                    name,
                    value: EnvelopeDefinition {
                        target: self
                            .target
                            .ok_or("Choose the Part or Instance to surround")?,
                        front: front.resolve(document)?,
                        back: back.resolve(document)?,
                        left: left.resolve(document)?,
                        right: right.resolve(document)?,
                        top: top.resolve(document)?,
                        label: self.label.clone(),
                    },
                }
            }
            ArchitectureKind::Paving | ArchitectureKind::Ramp => {
                let fields = self.paving.as_ref().ok_or("Missing path settings")?;
                let path = fields.definition(document, &self.outline, self.body)?;
                if self.kind == ArchitectureKind::Ramp {
                    paving::Fields::resolve(document, &path)?;
                }
                ArchitectureCommand::Paving {
                    edit: self.feature,
                    name,
                    path: Box::new(path),
                    material: fields.material,
                }
            }
            ArchitectureKind::Ceiling => ArchitectureCommand::Ceiling {
                edit: self.feature,
                name,
                ceiling: Box::new(self.ceiling.definition(document, self.level, self.body)?),
            },
            ArchitectureKind::Roof => ArchitectureCommand::Roof {
                edit: self.feature,
                name,
                roof: model::RoofDefinition {
                    output: BodyOutput { body: self.body },
                    level: self.level.ok_or("Choose the level")?,
                    outline: self.outline.dimensions(document)?,
                    offset: self.elevation.resolve(document)?,
                    thickness: self.thickness.resolve(document)?,
                    pitch: self.roof_pitch.resolve(document)?,
                    direction: if self.roof_shape == model::RoofShape::Single {
                        self.roof_direction.resolve(document)?
                    } else {
                        model::angle(0.)
                    },
                },
                construction: model::RoofConstruction {
                    shape: self.roof_shape,
                    base_material: self.roof_material,
                    covering: match self.covering_material {
                        Some(material) => {
                            Some((self.covering_thickness.resolve(document)?, material))
                        }
                        None => None,
                    },
                },
            },
            ArchitectureKind::Slab | ArchitectureKind::Pedestal => {
                let pedestal = self.kind == ArchitectureKind::Pedestal;
                let options = if pedestal {
                    self.pedestal.options(document)?
                } else {
                    None
                };
                let outline = if options
                    .as_ref()
                    .is_some_and(|options| options.footprint.is_some())
                {
                    vec![]
                } else {
                    self.outline.dimensions(document)?
                };
                ArchitectureCommand::Slab {
                    edit: self.feature,
                    name,
                    slab: SlabDefinition {
                        room_walls: vec![],
                        output: BodyOutput { body: self.body },
                        level: self.level.ok_or("Choose the level")?,
                        kind: if pedestal {
                            SlabKind::Pedestal
                        } else {
                            SlabKind::Slab
                        },
                        outline,
                        pedestal: options,
                        thickness: (pedestal || self.override_thickness)
                            .then(|| self.thickness.resolve(document))
                            .transpose()?,
                        holes: self.holes.clone(),
                    },
                }
            }
            ArchitectureKind::Stair => {
                let stair = self.stair(document)?;
                let copy_exterior = self.copy_exterior_from == Some(stair.level);
                ArchitectureCommand::Stair {
                    edit: self.feature,
                    name,
                    stair,
                    copy_exterior,
                }
            }
        })
    }
    fn level_combo(
        ui: &mut egui::Ui,
        id: &str,
        levels: &[(EntityId, String)],
        value: &mut Option<EntityId>,
        none: Option<&str>,
    ) -> bool {
        Self::choice_combo(ui, id, levels, value, none).1
    }
    fn choice_combo(
        ui: &mut egui::Ui,
        id: &str,
        choices: &[(EntityId, String)],
        value: &mut Option<EntityId>,
        none: Option<&str>,
    ) -> (egui::Response, bool) {
        let mut changed = false;
        let selected = value
            .and_then(|v| {
                choices
                    .iter()
                    .find(|(id, _)| *id == v)
                    .map(|(_, n)| n.clone())
            })
            .or(none.map(str::to_owned))
            .unwrap_or_else(|| "Choose a level".into());
        let combo = controls::inspector_combo(ui, id)
            .selected_text(selected)
            .show_ui(ui, |ui| {
                if let Some(none) = none {
                    changed |= ui.selectable_value(value, None, none).changed();
                }
                for (id, name) in choices {
                    changed |= ui.selectable_value(value, Some(*id), name).changed();
                }
            });
        (combo.response, changed)
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_layout(ui);
        crate::controls::inspector_tool_label(ui, self.inspector_title());
        let mut changed = false;
        let levels: Vec<_> = model::levels(document)
            .map(|e| (e.id, e.name.clone()))
            .collect();
        match self.kind {
            ArchitectureKind::Envelope | ArchitectureKind::Guide => {
                let existing: Vec<_> = match self.kind {
                    ArchitectureKind::Envelope => model::envelopes(document)
                        .map(|e| (e.id, e.name.clone()))
                        .collect(),
                    _ => drawings::guides(document)
                        .map(|e| (e.id, e.name.clone()))
                        .collect(),
                };
                let before = self.existing;
                if Self::level_combo(
                    ui,
                    "architecture-existing",
                    &existing,
                    &mut self.existing,
                    Some(match self.kind {
                        ArchitectureKind::Envelope => "New envelope",
                        _ => "New guide",
                    }),
                ) {
                    changed = true;
                }
                if before != self.existing {
                    let loaded = match (self.kind, self.existing) {
                        (ArchitectureKind::Guide, Some(id)) => self.guide.load(document, id),
                        (ArchitectureKind::Guide, None) => Ok(()),
                        _ => self.load_envelope(document),
                    };
                    if let Err(error) = loaded {
                        self.error = Some(error);
                    }
                }
            }
            _ => {}
        }
        let naming = match self.kind {
            ArchitectureKind::Plant | ArchitectureKind::Equipment => false,
            ArchitectureKind::Level | ArchitectureKind::Envelope | ArchitectureKind::Guide => {
                self.existing.is_none()
            }
            _ => self.feature.is_none(),
        };
        if naming && !self.stair_base_draft() {
            ui.label(crate::localization::text("Name"));
            changed |= ui
                .add(
                    crate::controls::inspector_text_edit(&mut self.name)
                        .desired_width(ui.available_width()),
                )
                .changed();
        }
        ui.separator();
        match self.kind {
            ArchitectureKind::Level => {
                changed |= self.show_level_dimensions(ui, true);
                if let Ok(Some((_, ground))) = model::ground(document)
                    && ui
                        .button(crate::localization::text("Use ground elevation"))
                        .clicked()
                {
                    self.elevation.set_exact_literal(ground.elevation_mm, "mm");
                    changed = true;
                }
                if self.existing.is_some() {
                    ui.small(crate::localization::text(
                        "Editing a level rebuilds every slab, stair and wall placed on it.",
                    ));
                }
                if self.existing.is_none()
                    && let Ok(parameters) = multicad_core::parameters::evaluate(document)
                {
                    let source = self.level_definition(document).ok().and_then(|value| {
                        model::level_below(document, &parameters, &value.elevation)
                            .ok()
                            .flatten()
                    });
                    changed |= self.show_copy_exterior_offer(ui, document, &parameters, source);
                }
            }
            ArchitectureKind::CurtainWall | ArchitectureKind::Beam | ArchitectureKind::Column => {
                if let Some(fields) = &mut self.member {
                    changed |= fields.show(ui, document, &levels, &mut self.level);
                }
            }
            ArchitectureKind::Paving | ArchitectureKind::Ramp => {
                if let Some(fields) = &mut self.paving {
                    changed |= fields.show(ui, document);
                }
                if self.kind == ArchitectureKind::Ramp
                    && let Some(fields) = &self.paving
                {
                    fields.summary(ui, document, &mut self.outline, self.body);
                }
                changed |=
                    self.outline
                        .show(ui, document, crate::localization::text("the site plan"));
            }
            ArchitectureKind::Ceiling => {
                ui.label(crate::localization::text("Level"));
                if Self::level_combo(ui, "ceiling-level", &levels, &mut self.level, None) {
                    self.ceiling.reset_room();
                    changed = true;
                }
                changed |= self.ceiling.show(ui, document, self.level);
            }
            ArchitectureKind::Roof => changed |= self.show_roof(ui, document, &levels),
            ArchitectureKind::Slab => changed |= self.show_slab(ui, document, &levels),
            ArchitectureKind::Pedestal => changed |= self.show_pedestal(ui, document, &levels),
            ArchitectureKind::Stair => {
                changed |= self.show_stair(ui, document, &levels);
            }
            ArchitectureKind::Envelope => {
                ui.label(crate::localization::text("Target Part or Instance"));
                let targets: Vec<_> = document
                    .entities()
                    .filter(|e| {
                        matches!(
                            e.data,
                            EntityData::Part { .. } | EntityData::Instance { .. }
                        )
                    })
                    .map(|e| (e.id, e.name.clone()))
                    .collect();
                changed |=
                    Self::level_combo(ui, "envelope-target", &targets, &mut self.target, None);
                for (field, (label, help)) in self.clearances.iter_mut().zip(CLEARANCES) {
                    changed |= field.show(ui, label, help);
                }
                ui.label(crate::localization::text("Label"));
                changed |= ui.text_edit_singleline(&mut self.label).changed();
                ui.small(crate::localization::text("The envelope follows the target's placement and is checked for overlaps with check_clearances."));
            }
            ArchitectureKind::Plant => {
                if let Some(plant) = &mut self.plant {
                    changed |= plant.show(ui);
                }
            }
            ArchitectureKind::Equipment => {
                changed |= self.equipment.show(ui, document);
            }
            ArchitectureKind::Guide => {
                changed |= self.guide.show(ui, document);
            }
        }
        ui.separator();
        form::preview_status(ui, self.stamp, preview);
        let validation = self.request(document, enabled);
        if let Err(error) = &validation {
            if self.picking_level_elevation() {
                ui.label(crate::localization::feedback(error));
            } else if !(enabled
                && (self.awaiting_stair_placement() || self.awaiting_plant_placement()))
            {
                ui.colored_label(
                    egui::Color32::LIGHT_RED,
                    crate::localization::feedback(error),
                );
            }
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
                    request: ModelRequest::Architecture(Box::new(request)),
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
    use multicad_core::commands::{Actor, Channel, Session};
    use multicad_model::Compiler;

    fn apply(session: &mut Session, panel: &ArchitecturePanel) -> ModelPrepared {
        let prepared = panel
            .request(session.document(), true)
            .unwrap()
            .prepare(session, Actor::local(Channel::Ui))
            .unwrap();
        Compiler::default()
            .compile(prepared.prepared.document(), session.revision())
            .unwrap();
        prepared
    }
    #[test]
    fn graphical_stair_placement_uses_the_level_plane_and_survives_native_edit_history_and_reopen()
    {
        use multicad_core::project_file::{self, ProjectFile};
        let (mut session, levels, _, _) = crate::architecture_view::tests::building();
        let mut panel =
            ArchitecturePanel::stairs(session.document(), "Upper stair".into()).unwrap();
        panel.seed_new_level(session.document(), Some(levels[1]));
        assert!(
            panel
                .request(session.document(), true)
                .unwrap_err()
                .contains("first riser")
        );
        let before = session.document().clone();
        let ctx = egui::Context::default();
        let camera = crate::camera::Camera {
            roll: 0.0,
            yaw: 0.,
            pitch: std::f32::consts::FRAC_PI_2,
            target: [0., 0., 3000.],
            scale: 0.1,
            perspective: false,
        };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
        let click = |panel: &mut ArchitecturePanel, point: [f64; 2]| {
            let p = camera.project([point[0] as f32, point[1] as f32, 3000.], rect);
            let mut changed = false;
            let mut output = ctx.run_ui(Default::default(), |ui| {
                changed = panel.viewport(
                    session.document(),
                    session.revision(),
                    session.parameters(),
                    TerminationViewport {
                        scene: None,
                        report: None,
                        camera,
                        rect,
                        pointer: Some(egui::pos2(p[0], p[1])),
                        clicked: true,
                        painter: ui.painter(),
                        section: None,
                    },
                );
            });
            output.textures_delta.clear();
            (changed, output.shapes)
        };
        let (changed, shapes) = click(&mut panel, [1003., 504.]);
        assert!(changed);
        for label in [
            "Upper · Click to set the walking direction",
            "Walking direction",
            "First riser",
        ] {
            assert!(shapes.iter().any(|entry| matches!(&entry.shape, egui::Shape::Text(text) if text.galley.text() == label)));
        }
        assert_eq!(panel.start, [1000., 500.]);
        assert!(!click(&mut panel, [1003., 504.]).0);
        assert!(panel.error.as_ref().unwrap().contains("direction away"));
        assert!(panel.request(session.document(), true).is_err());
        assert!(click(&mut panel, [1003., 1504.]).0);
        assert!(!panel.stair_placing);
        assert!((panel.direction_deg - 90.).abs() < 1e-9);
        assert_eq!(session.document(), &before);
        let prepared = apply(&mut session, &panel);
        let feature = prepared.outputs[0].feature;
        let body = prepared.outputs[0].body;
        session.commit(prepared.prepared).unwrap();
        let compiled = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let native = compiled.snapshot();
        let shape = &native.shapes[&feature];
        assert_eq!(shape.solid_count, 1);
        for (actual, expected) in shape.bounds.min.iter().zip([500., 500., 3000.]) {
            assert!((actual - expected).abs() < 1e-6);
        }
        for (actual, expected) in shape.bounds.max.iter().zip([1500., 4820., 6000.]) {
            assert!((actual - expected).abs() < 1e-6);
        }
        let placed = session.document().clone();
        let mut edit =
            ArchitecturePanel::existing(session.document(), feature, "Upper stair".into()).unwrap();
        assert!(!edit.stair_placing);
        edit.stair_placing = true;
        // Move through the same real camera/plane hit path without changing identities.
        let move_click = |panel: &mut ArchitecturePanel, point: [f64; 2]| {
            let p = camera.project([point[0] as f32, point[1] as f32, 3000.], rect);
            let mut output = ctx.run_ui(Default::default(), |ui| {
                assert!(panel.viewport(
                    session.document(),
                    session.revision(),
                    session.parameters(),
                    TerminationViewport {
                        scene: None,
                        report: None,
                        camera,
                        rect,
                        pointer: Some(egui::pos2(p[0], p[1])),
                        clicked: true,
                        painter: ui.painter(),
                        section: None,
                    }
                ));
            });
            output.textures_delta.clear();
        };
        move_click(&mut edit, [2503., 504.]);
        move_click(&mut edit, [3503., 504.]);
        assert_eq!(
            session.document(),
            &placed,
            "a draft move is cancellable and source-neutral"
        );
        let prepared = apply(&mut session, &edit);
        assert_eq!(
            (prepared.outputs[0].feature, prepared.outputs[0].body),
            (feature, body)
        );
        session.commit(prepared.prepared).unwrap();
        let edited = session.document().clone();
        session
            .undo(session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(session.document(), &placed);
        session
            .redo(session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(session.document(), &edited);
        let mut bytes = vec![];
        project_file::write(
            &ProjectFile::new(edited.clone()).unwrap(),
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
        .project;
        let stair = model::read_stair(&reopened.document, feature).unwrap();
        assert_eq!(stair.output.body, body);
        assert_eq!(stair.level, levels[1]);
        assert_eq!(stair.start, [length(2500.), length(500.)]);
        assert_eq!(stair.direction_deg, 0.);
        Compiler::default().compile(&reopened.document, 0).unwrap();
    }

    #[test]
    fn roof_panel_keeps_the_edited_part_level_outline_and_slope() {
        let (mut session, levels, _, _) = crate::architecture_view::tests::building();
        let mut panel =
            ArchitecturePanel::new(session.document(), "Canopy".into(), ArchitectureKind::Roof)
                .unwrap();
        panel.seed_new_level(session.document(), Some(levels[1]));
        panel
            .command_path(&[[0., 0.], [2000., 0.], [2000., 1500.], [0., 1500.]], true)
            .unwrap();
        let first = apply(&mut session, &panel);
        let id = first.outputs[0].feature;
        let part = first.outputs[0].body;
        session.commit(first.prepared).unwrap();
        let mut edit =
            ArchitecturePanel::existing(session.document(), id, "Canopy".into()).unwrap();
        assert_eq!(edit.level, Some(levels[1]));
        edit.level = Some(levels[0]);
        edit.roof_pitch = DimensionField::from_dimension(&model::angle(20.), "deg").unwrap();
        edit.roof_direction = DimensionField::from_dimension(&model::angle(135.), "deg").unwrap();
        edit.thickness = mm(126.).unwrap();
        edit.elevation = mm(2100.).unwrap();
        edit.command_path(&[[0., 0.], [2400., 0.], [2000., 1400.]], true)
            .unwrap();
        let updated = apply(&mut session, &edit);
        assert_eq!(updated.outputs[0].body, part);
        session.commit(updated.prepared).unwrap();
        let roof = model::read_roof(session.document(), id).unwrap();
        assert_eq!(roof.level, levels[0]);
        assert_eq!(roof.outline.len(), 3);
        assert_eq!(roof.pitch, model::angle(20.));
        assert_eq!(roof.direction, model::angle(135.));
        assert_eq!(roof.thickness, length(126.));
        assert_eq!(roof.offset, length(2100.));
        let panel = ArchitecturePanel::existing(session.document(), id, "Canopy".into()).unwrap();
        let ArchitectureCommand::Roof { roof: restored, .. } =
            panel.request(session.document(), true).unwrap()
        else {
            panic!()
        };
        assert_eq!(restored, roof);
    }

    #[test]
    fn panel_creates_a_level_slab_stair_and_envelope_and_reopens_the_stair() {
        let mut session = Session::new(Document::new("Levels panel").unwrap()).unwrap();
        let panel = ArchitecturePanel::level(session.document(), "Ground".into(), None).unwrap();
        assert_eq!(panel.kind, ArchitectureKind::Level);
        let prepared = apply(&mut session, &panel);
        session.commit(prepared.prepared).unwrap();
        let level = model::levels(session.document()).next().unwrap().id;

        let panel =
            ArchitecturePanel::new(session.document(), "Floor".into(), ArchitectureKind::Slab)
                .unwrap();
        assert_eq!(panel.kind, ArchitectureKind::Slab);
        assert_eq!(panel.level, Some(level));
        let prepared = apply(&mut session, &panel);
        let slab = prepared.outputs[0].body;
        session.commit(prepared.prepared).unwrap();

        let panel =
            ArchitecturePanel::new(session.document(), "Stair".into(), ArchitectureKind::Stair)
                .unwrap();
        let prepared = apply(&mut session, &panel);
        let stair = prepared.outputs[0].feature;
        session.commit(prepared.prepared).unwrap();

        let mut panel = ArchitecturePanel::new(
            session.document(),
            "Access".into(),
            ArchitectureKind::Envelope,
        )
        .unwrap();
        assert!(
            panel.request(session.document(), true).is_err(),
            "needs a target"
        );
        panel.target = Some(slab);
        let prepared = apply(&mut session, &panel);
        session.commit(prepared.prepared).unwrap();
        assert_eq!(model::envelopes(session.document()).count(), 1);

        // Reopened, the stair keeps its Part and edits through its feature.
        let mut edit =
            ArchitecturePanel::existing(session.document(), stair, "Stair".into()).unwrap();
        assert_eq!(edit.kind, ArchitectureKind::Stair);
        edit.risers = 15;
        let command = edit.request(session.document(), true).unwrap();
        assert_eq!(command.edit_id(), Some(stair));
        let prepared = command
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(prepared.outputs[0].feature, stair);

        // Editing the level is an ordinary source transaction.
        let mut level_edit =
            ArchitecturePanel::level(session.document(), String::new(), Some(level)).unwrap();
        level_edit.elevation = mm(300.).unwrap();
        let command = level_edit.request(session.document(), true).unwrap();
        assert_eq!(command.edit_id(), None);
        let prepared = command
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        let model = Compiler::default()
            .compile(prepared.prepared.document(), session.revision())
            .unwrap();
        assert!(
            model.snapshot().envelope_boxes.len() == 1,
            "the envelope box follows the rebuilt slab"
        );

        // A floor plan guide generates a view for each linked level, including
        // the stair destination. Rerunning updates the existing views.
        let guide =
            ArchitecturePanel::new(session.document(), "Plans".into(), ArchitectureKind::Guide)
                .unwrap();
        assert_eq!(guide.guide.levels.len(), 2);
        let prepared = apply(&mut session, &guide);
        session.commit(prepared.prepared).unwrap();
        let guide_id = drawings::guides(session.document()).next().unwrap().id;
        let count = |s: &Session| {
            drawings::books(s.document())
                .map(|b| {
                    drawings::read(s.document(), b)
                        .unwrap()
                        .pages
                        .iter()
                        .map(|p| p.views.len())
                        .sum::<usize>()
                })
                .sum::<usize>()
        };
        assert_eq!(count(&session), 2);
        let mut rerun =
            ArchitecturePanel::new(session.document(), String::new(), ArchitectureKind::Guide)
                .unwrap();
        rerun.existing = Some(guide_id);
        rerun.guide.load(session.document(), guide_id).unwrap();
        rerun.guide.cut_height = mm(1100.).unwrap();
        let prepared = apply(&mut session, &rerun);
        session.commit(prepared.prepared).unwrap();
        assert_eq!(count(&session), 2, "the rerun updates the linked views");
        rerun.guide.levels.clear();
        assert!(
            rerun
                .request(session.document(), true)
                .unwrap_err()
                .contains("at least one level")
        );

        let mut panel =
            ArchitecturePanel::new(session.document(), "Floor".into(), ArchitectureKind::Slab)
                .unwrap();
        panel.outline.set_text(1, 0, "four");
        assert!(
            panel
                .request(session.document(), true)
                .unwrap_err()
                .contains("Corner 2 x")
        );
    }

    /// Two closed 200 mm rooms side by side on the ground level.
    fn two_rooms(session: &mut Session, level: EntityId) -> [EntityId; 2] {
        use multicad_core::model::{
            Justification, NewType, NewTypeKind, WallChange, WallDefinition, WallRequest,
            WallTypeDefinition,
        };
        let ty = NewType::new(
            "Wall 200",
            NewTypeKind::Wall(WallTypeDefinition {
                thickness: length(200.),
                height: length(2500.),
                justification: Justification::Center,
                material: None,
            }),
        );
        let mut walls = [EntityId::new(); 2];
        for (k, x0) in [0., 6000.].into_iter().enumerate() {
            let path = [[0., 0.], [4000., 0.], [4000., 3000.], [0., 3000.]]
                .iter()
                .map(|p| [length(p[0] + x0), length(p[1])])
                .collect();
            let request = WallRequest::new(
                format!("Room {}", k + 1),
                WallDefinition {
                    route: None,
                    tilt_deg: 0.,
                    stair_cut: None,
                    automatic_slab: false,
                    layer_placement: None,
                    output: BodyOutput {
                        body: EntityId::new(),
                    },
                    wall_type: ty.id,
                    path,
                    closed: true,
                    level: Some(level),
                    base_z: length(0.),
                    thickness: None,
                    height: None,
                    justification: None,
                    openings: vec![],
                    cutouts: vec![],
                },
            );
            let types = if k == 0 { vec![ty.clone()] } else { vec![] };
            let prepared = model::prepare_wall_change(
                session,
                session.revision(),
                Actor::local(Channel::Ui),
                &types,
                &WallChange::Create(&request),
            )
            .unwrap();
            walls[k] = prepared.outputs[0].feature;
            session.commit(prepared.prepared).unwrap();
        }
        walls
    }

    #[test]
    fn ceiling_selects_one_of_two_rooms_and_reopens_without_copying_the_boundary() {
        let (mut session, levels, _, _) = crate::architecture_view::tests::building();
        let [first, second] = two_rooms(&mut session, levels[0]);
        let mut panel = ArchitecturePanel::new(
            session.document(),
            "Ceiling".into(),
            ArchitectureKind::Ceiling,
        )
        .unwrap();
        panel.level = Some(levels[0]);
        assert!(panel.request(session.document(), true).is_err());
        panel.ceiling.walls = vec![second];
        let prepared = apply(&mut session, &panel);
        let id = prepared.outputs[0].feature;
        let body = prepared.outputs[0].body;
        session.commit(prepared.prepared).unwrap();
        let mut edit =
            ArchitecturePanel::existing(session.document(), id, "Ceiling".into()).unwrap();
        assert_eq!(edit.ceiling.walls, vec![second]);
        edit.ceiling.walls = vec![first];
        let changed = apply(&mut session, &edit);
        assert_eq!(changed.outputs[0].body, body);
        assert_eq!(
            model::read_ceiling(changed.prepared.document(), id)
                .unwrap()
                .walls,
            vec![first]
        );
    }

    #[test]
    fn room_footprint_preserves_the_selected_slab_level_and_native_elevation() {
        let (mut session, levels, _, _) = crate::architecture_view::tests::building();
        let [first, second] = two_rooms(&mut session, levels[0]);
        let before = session.document().clone();
        let mut floor = ArchitecturePanel::new(
            session.document(),
            "Upper floor".into(),
            ArchitectureKind::Slab,
        )
        .unwrap();
        floor.seed_new_level(session.document(), Some(levels[1]));
        floor.room = Some(second);
        floor.use_room(session.document()).unwrap();
        assert_eq!(
            floor.level,
            Some(levels[1]),
            "copying a footprint must not change the selected level"
        );
        let prepared = apply(&mut session, &floor);
        let feature = prepared.outputs[0].feature;
        let body = prepared.outputs[0].body;
        let slab = model::read_slab(prepared.prepared.document(), feature).unwrap();
        assert_eq!(slab.level, levels[1]);
        let native = Compiler::default()
            .compile(prepared.prepared.document(), session.revision())
            .unwrap();
        let shape = &native.snapshot().shapes[&feature];
        assert!((shape.bounds.min[2] - 2800.).abs() < 1e-6);
        assert!((shape.bounds.max[2] - 3000.).abs() < 1e-6);
        assert_eq!(floor.room_boundary, RoomBoundary::Outside);
        for (lo, hi, expected_lo, expected_hi) in [
            (shape.bounds.min[0], shape.bounds.max[0], 5900., 10100.),
            (shape.bounds.min[1], shape.bounds.max[1], -100., 3100.),
        ] {
            assert!((lo - expected_lo).abs() < 1e-6);
            assert!((hi - expected_hi).abs() < 1e-6);
        }
        assert!((shape.volume_mm3 - 4200. * 3200. * 200.).abs() < 1e-3);
        assert_eq!(session.document(), &before);
        session.commit(prepared.prepared).unwrap();

        let mut edit =
            ArchitecturePanel::existing(session.document(), feature, String::new()).unwrap();
        edit.room = Some(first);
        edit.use_room(session.document()).unwrap();
        let changed = apply(&mut session, &edit);
        assert_eq!(changed.outputs[0].feature, feature);
        assert_eq!(changed.outputs[0].body, body);
        assert_eq!(
            model::read_slab(changed.prepared.document(), feature)
                .unwrap()
                .level,
            levels[1]
        );

        floor.level = None;
        floor.use_room(session.document()).unwrap();
        assert_eq!(
            floor.level,
            Some(levels[0]),
            "an unassigned slab can inherit the room level"
        );
    }

    #[test]
    fn a_floor_reuses_one_explicit_room_boundary_and_previews_only_that_room() {
        let mut session = Session::new(Document::new("Room floor").unwrap()).unwrap();
        let panel = ArchitecturePanel::level(session.document(), "Ground".into(), None).unwrap();
        let prepared = apply(&mut session, &panel);
        session.commit(prepared.prepared).unwrap();
        let level = model::levels(session.document()).next().unwrap().id;
        let [first, second] = two_rooms(&mut session, level);
        assert_eq!(rooms(session.document()).len(), 2);

        let mut floor =
            ArchitecturePanel::new(session.document(), "Floor".into(), ArchitectureKind::Slab)
                .unwrap();
        assert!(floor.outlines());
        assert!(
            floor.use_room(session.document()).is_err(),
            "a room must be chosen"
        );
        floor.room = Some(second);
        floor.room_boundary = RoomBoundary::Inside;
        floor.use_room(session.document()).unwrap();
        let points = floor.outline.positions(session.document()).unwrap();
        // Only room 2's inside faces: 3800 x 2800 between x = 6100 and 9900.
        assert_eq!(points.len(), 4);
        assert!(points.iter().all(|p| (6100. ..=9900.).contains(&p[0])));
        let prepared = apply(&mut session, &floor);
        let feature = prepared.outputs[0].feature;
        let model = Compiler::default()
            .compile(prepared.prepared.document(), session.revision())
            .unwrap();
        let volume = model.snapshot().shapes[&feature].volume_mm3;
        assert!((volume - 3800. * 2800. * 200.).abs() < 1e-3, "{volume}");

        // The wall path keeps its authored dimensions; outside faces grow.
        floor.room = Some(first);
        floor.room_boundary = RoomBoundary::Path;
        floor.use_room(session.document()).unwrap();
        assert_eq!(
            floor.outline.dimensions(session.document()).unwrap(),
            model::read_wall(session.document(), first).unwrap().path
        );
        floor.room_boundary = RoomBoundary::Outside;
        floor.use_room(session.document()).unwrap();
        let points = floor.outline.positions(session.document()).unwrap();
        assert!(points.contains(&[-100., -100.]) && points.contains(&[4100., 3100.]));

        // The boundary overlay and outline paint through the viewport path.
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().clone();
            let view = TerminationViewport {
                scene: None,
                report: None,
                camera: crate::camera::Camera::default(),
                rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.)),
                pointer: None,
                clicked: false,
                painter: &painter,
                section: None,
            };
            assert!(!floor.viewport(
                session.document(),
                session.revision(),
                session.parameters(),
                view
            ));
        })
        .drop_without_applying_deltas();
        let missing = room_boundary(session.document(), EntityId::new(), RoomBoundary::Inside);
        assert!(missing.is_err());
    }
}

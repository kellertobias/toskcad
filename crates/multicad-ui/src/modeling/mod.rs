//! Reusable modeling forms. Native geometry and document commits belong to the
//! composition root; painting a form never changes the canonical document.
mod advanced;
mod alignment_panel;
mod architecture;
pub(crate) use architecture::ArchitectureKind;
mod body_choices;
mod boolean;
mod boolean_edit;
mod cabinet;
pub mod cabinet_edit;
mod compound_cutout;
mod controller;
pub(crate) mod diagram;
pub(crate) mod dimension;
pub(crate) mod drag_snap;
mod edge_treatment;
pub(crate) use edge_treatment::fillet_choice_focused;
mod equipment;
mod extrude;
mod extrude_operation;
mod fdm_aid;
mod fence;
mod wood_box;
pub(crate) use fence::fence_target;
pub(crate) use outline::OutlineKey;
mod flat_panel;
mod form;
mod frame;
mod member_placement;
#[cfg(test)]
pub(crate) use frame::plane_choices as frame_plane_choices;
mod gear;
pub(crate) mod gizmo;
mod group_edit;
#[cfg(test)]
mod group_fixture;
mod guide_fields;
mod joinery_fields;
mod joint;
mod machining;
mod mechanical_part;
pub(crate) mod names;
#[cfg(test)]
pub(crate) mod native_fixture;
mod object_basis;
mod opening;
mod operation_guide;
mod outline;
mod panel_face;
#[cfg(test)]
pub(crate) mod panel_fixture;
mod paneling;
mod placement;
mod plant;
mod primitive;
mod primitive_command;
mod profile_connection;
mod revolve;
mod route;
mod scale_gizmo;
mod scaling;
mod screw_connection;
mod sheet;
pub(crate) mod sheet_bend;
mod sheet_fasteners;
mod split;
mod surface_structure;
mod termination;
mod thread;
pub(crate) mod transform_coordinates;
pub(crate) mod value_entry;
mod wall;
mod wall_junctions;
mod wall_layers;
mod weld_connection;
mod weld_form;
mod weldment;

pub use advanced::{AdvancedCommand, AdvancedKind, AdvancedSelection};
pub use alignment_panel::AlignmentCommand;
pub(crate) use controller::{MemberPlacementReferences, ToolSettings};
pub use controller::{ModelToolController, ModelToolOutcome, ProfileTarget};
pub use controller::{OperationViewport, PlacementViewportResult};
pub use edge_treatment::EdgeTreatmentCommand;
pub use extrude::{ExtrudeCapabilities, ExtrudeEvent, ExtrudePanel};
pub(crate) use flat_panel::{FlatPanelProfile, FlatPanelTool};
pub use form::ModelRequest;
pub use gear::GearPairCommand;
pub(crate) use gizmo::exact_gizmo_entry_open;
pub use gizmo::{GizmoBasis, PlacementViewport, TransformSnap};
use multicad_core::document::EntityId;
pub use object_basis::{ObjectGizmoBasis, object_gizmo_basis};
pub use operation_guide::{GuideLine, ProfileGuide, anchor as profile_anchor};
pub(crate) use panel_face::{
    seeded_message, selected_drill_targets, selected_panels, selected_part, with_opposite_sides,
};
pub(crate) use placement::points::{SnapPoint, nearest as nearest_snap_point, snap_points};
pub use placement::{PlacementCommand, PlacementMode};
pub(crate) use profile_connection::{ProfileConnectorPick, profile_cap_frame};
pub use scale_gizmo::ScaleViewport;
pub use scaling::ScaleCommand;
pub use screw_connection::ScrewConnectionCommand;
pub(crate) use screw_connection::{
    HardwareLibraryRequest, ScrewConnectionPick, ScrewConnectionPickKind,
};
pub(crate) use split::SplitInputField;
pub use termination::TerminationViewport;
pub(crate) use weld_connection::is_batten_part;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelingTool {
    Extrude,
    Box,
    Cylinder,
    Sphere,
    Thread,
    Gear,
    MechanicalPart,
    ScrewConnection,
    ProfileConnection,
    SurfaceStructure,
    Revolve,
    Boolean,
    Split,
    Move,
    Copy,
    Align,
    Scale,
    EdgeTreatment,
    Wall,
    Fence,
    Door,
    Window,
    Cutout,
    Level,
    Slab,
    CurtainWall,
    Paving,
    Ramp,
    Ceiling,
    Roof,
    Beam,
    Column,
    Pedestal,
    Stair,
    ServiceEnvelope,
    DrawingGuide,
    Plant,
    Equipment,
    Cabinet,
    WoodBox,
    Paneling,
    AttachedPaneling,
    Panel,
    Joint,
    Machining,
    ShelfPins,
    LooseTenon,
    FdmBridge,
    FdmSupport,
    Member,
    Frame,
    Connection,
    Weld,
    WeldSchedule,
    Sheet,
    Advanced(AdvancedKind),
}
impl ModelingTool {
    pub(crate) fn is_architecture(self) -> bool {
        self.architecture_form().is_some()
            || matches!(
                self,
                Self::Wall
                    | Self::Fence
                    | Self::Door
                    | Self::Window
                    | Self::Cutout
                    | Self::Stair
                    | Self::Plant
                    | Self::Equipment
            )
    }

    /// Operations that open one of the Architecture forms directly.
    pub(crate) fn architecture_form(self) -> Option<ArchitectureKind> {
        match self {
            Self::Level => Some(ArchitectureKind::Level),
            Self::Slab => Some(ArchitectureKind::Slab),
            Self::CurtainWall => Some(ArchitectureKind::CurtainWall),
            Self::Paving => Some(ArchitectureKind::Paving),
            Self::Ramp => Some(ArchitectureKind::Ramp),
            Self::Ceiling => Some(ArchitectureKind::Ceiling),
            Self::Roof => Some(ArchitectureKind::Roof),
            Self::Beam => Some(ArchitectureKind::Beam),
            Self::Column => Some(ArchitectureKind::Column),
            Self::Pedestal => Some(ArchitectureKind::Pedestal),
            Self::ServiceEnvelope => Some(ArchitectureKind::Envelope),
            Self::DrawingGuide => Some(ArchitectureKind::Guide),
            _ => None,
        }
    }

    pub fn fdm_kind(self) -> Option<multicad_core::model::AidKind> {
        use multicad_core::model::AidKind;
        match self {
            Self::FdmBridge => Some(AidKind::Bridge),
            Self::FdmSupport => Some(AidKind::Support),
            _ => None,
        }
    }
    pub const ALL: [Self; 62] = [
        Self::Box,
        Self::Cylinder,
        Self::Sphere,
        Self::Thread,
        Self::Gear,
        Self::MechanicalPart,
        Self::ScrewConnection,
        Self::ProfileConnection,
        Self::SurfaceStructure,
        Self::Wall,
        Self::Fence,
        Self::Door,
        Self::Window,
        Self::Cutout,
        Self::Level,
        Self::Slab,
        Self::CurtainWall,
        Self::Paving,
        Self::Ramp,
        Self::Ceiling,
        Self::Roof,
        Self::Beam,
        Self::Column,
        Self::Pedestal,
        Self::Stair,
        Self::ServiceEnvelope,
        Self::DrawingGuide,
        Self::Plant,
        Self::Equipment,
        Self::Cabinet,
        Self::WoodBox,
        Self::Paneling,
        Self::AttachedPaneling,
        Self::Panel,
        Self::Joint,
        Self::Machining,
        Self::ShelfPins,
        Self::LooseTenon,
        Self::FdmBridge,
        Self::FdmSupport,
        Self::Member,
        Self::Frame,
        Self::Connection,
        Self::Weld,
        Self::WeldSchedule,
        Self::Sheet,
        Self::Extrude,
        Self::Revolve,
        Self::Boolean,
        Self::Split,
        Self::Move,
        Self::Copy,
        Self::Align,
        Self::Scale,
        Self::EdgeTreatment,
        Self::Advanced(AdvancedKind::Shell),
        Self::Advanced(AdvancedKind::Sweep),
        Self::Advanced(AdvancedKind::Loft),
        Self::Advanced(AdvancedKind::Draft),
        Self::Advanced(AdvancedKind::Mirror),
        Self::Advanced(AdvancedKind::LinearPattern),
        Self::Advanced(AdvancedKind::CircularPattern),
    ];
    pub fn advanced_kind(self) -> Option<AdvancedKind> {
        match self {
            Self::Advanced(kind) => Some(kind),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Extrude => "extrude",
            Self::Box => "box",
            Self::Cylinder => "cylinder",
            Self::Sphere => "sphere",
            Self::Thread => "thread",
            Self::ScrewConnection => "screw-connection",
            Self::ProfileConnection => "profile-connection",
            Self::SurfaceStructure => "surface-structure",
            Self::Gear => "gear",
            Self::MechanicalPart => "mechanical-part",
            Self::Revolve => "revolve",
            Self::Boolean => "boolean",
            Self::Split => "split",
            Self::Move => "move",
            Self::Copy => "placed-copy",
            Self::Align => "align",
            Self::Scale => "scale",
            Self::EdgeTreatment => "edge-treatment",
            Self::Wall => "wall",
            Self::Fence => "fence",
            Self::Door => "door",
            Self::Window => "window-tool",
            Self::Cutout => "vertical-cutout",
            Self::Level => "level",
            Self::Slab => "floor-slab",
            Self::CurtainWall => "curtain-wall",
            Self::Paving => "paved-path",
            Self::Ramp => "ramp",
            Self::Ceiling => "ceiling",
            Self::Roof => "roof",
            Self::Beam => "beam",
            Self::Column => "column",
            Self::Pedestal => "pedestal",
            Self::Stair => "stairs",
            Self::ServiceEnvelope => "service-envelope",
            Self::DrawingGuide => "drawing-guide",
            Self::Plant => "plant",
            Self::Equipment => "equipment",
            Self::WoodBox => "wood-box",
            Self::Paneling => "paneling",
            Self::AttachedPaneling => "paneling-existing",
            Self::Cabinet => "cabinet",
            Self::Panel => "panel",
            Self::Joint => "joint",
            Self::Machining => "machining",
            Self::ShelfPins => "system32",
            Self::LooseTenon => "domino",
            Self::FdmBridge => "fdm-bridge",
            Self::FdmSupport => "fdm-support",
            Self::Member => "tube",
            Self::Frame => "frame",
            Self::Connection => "cope",
            Self::Weld => "weld-joint",
            Self::WeldSchedule => "weld-list",
            Self::Sheet => "sheet",
            Self::Advanced(kind) => match kind {
                AdvancedKind::Shell | AdvancedKind::Thickness => "shell",
                AdvancedKind::Sweep => "sweep",
                AdvancedKind::Loft => "loft",
                AdvancedKind::Draft => "draft",
                AdvancedKind::Mirror => "model-mirror",
                AdvancedKind::LinearPattern => "model-linear-pattern",
                AdvancedKind::CircularPattern => "model-circular-pattern",
            },
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Extrude => "Extrude",
            Self::Box => "Box",
            Self::Cylinder => "Cylinder",
            Self::Sphere => "Sphere",
            Self::Thread => "Thread",
            Self::ScrewConnection => "Attach screw connection",
            Self::ProfileConnection => "Connect profiles",
            Self::SurfaceStructure => "Surface Structure",
            Self::Gear => "Gear",
            Self::MechanicalPart => "Create hardware",
            Self::Revolve => "Revolve",
            Self::Boolean => "Boolean",
            Self::Split => "Split",
            Self::Move => "Move / Copy",
            Self::Copy => "Placed copy",
            Self::Align => "Align",
            Self::Scale => "Scale",
            Self::EdgeTreatment => "Fillet / Chamfer",
            Self::Wall => "Wall",
            Self::Fence => "Fence",
            Self::Door => "Door",
            Self::Window => "Window",
            Self::Cutout => "Cutout",
            Self::Level => "Levels",
            Self::Slab => "Floor slab",
            Self::CurtainWall => "Curtain wall",
            Self::Paving => "Paved path",
            Self::Ramp => "Ramp",
            Self::Ceiling => "Ceiling",
            Self::Roof => "Roof",
            Self::Beam => "Beam",
            Self::Column => "Column",
            Self::Pedestal => "Pedestal",
            Self::Stair => "Stairs",
            Self::ServiceEnvelope => "Service envelope",
            Self::DrawingGuide => "Drawing guide",
            Self::Plant => "Add Planting",
            Self::Equipment => "Add Equipment",
            Self::WoodBox => "Box",
            Self::Paneling => "Wall paneling",
            Self::AttachedPaneling => "Paneling",
            Self::Cabinet => "Add Cabinet",
            Self::Panel => "Panel",
            Self::Joint => "Panel joint",
            Self::Machining => "Machining",
            Self::ShelfPins => "System 32 shelf pins",
            Self::LooseTenon => "Domino joint",
            Self::FdmBridge => "Thin bridge",
            Self::FdmSupport => "Removable support",
            Self::Member => "Tube / profile",
            Self::Frame => "Frame",
            Self::Connection => "Joint",
            Self::Weld => "Weld joint",
            Self::WeldSchedule => "Weld schedule",
            Self::Sheet => "Create sheet part",
            Self::Advanced(kind) => match kind {
                AdvancedKind::Shell | AdvancedKind::Thickness => "Shell / Thickness",
                AdvancedKind::Sweep => "Sweep",
                AdvancedKind::Loft => "Loft",
                AdvancedKind::Draft => "Draft",
                AdvancedKind::Mirror => "Mirror",
                AdvancedKind::LinearPattern => "Linear pattern",
                AdvancedKind::CircularPattern => "Circular pattern",
            },
        }
    }
    pub fn icon(self) -> crate::icons::Icon {
        match self {
            Self::Extrude => crate::icons::Icon::Extrude,
            Self::Box => crate::icons::Icon::Box,
            Self::Cylinder => crate::icons::Icon::Cylinder,
            Self::Sphere => crate::icons::Icon::Sphere,
            Self::Thread => crate::icons::Icon::MechanicalScrew,
            Self::ScrewConnection => crate::icons::Icon::SheetFasteners,
            Self::ProfileConnection => crate::icons::Icon::Joint,
            Self::SurfaceStructure => crate::icons::Icon::Thickness,
            Self::Gear => crate::icons::Icon::Settings,
            Self::MechanicalPart => crate::icons::Icon::Assembly,
            Self::Revolve => crate::icons::Icon::Revolve,
            Self::Boolean => crate::icons::Icon::Boolean,
            Self::Split => crate::icons::Icon::Split,
            Self::Move => crate::icons::Icon::Transform,
            Self::Copy => crate::icons::Icon::LinearPattern,
            Self::Align => crate::icons::Icon::Link,
            Self::Scale => crate::icons::Icon::Scale,
            Self::EdgeTreatment => crate::icons::Icon::Edge,
            Self::Wall => crate::icons::Icon::Box,
            Self::Fence => crate::icons::Icon::Grid,
            Self::Door | Self::Window => crate::icons::Icon::Box,
            Self::Cutout => crate::icons::Icon::Cut,
            Self::Level => crate::icons::Icon::Edge,
            Self::CurtainWall | Self::Slab | Self::Ceiling | Self::Roof => {
                crate::icons::Icon::Thickness
            }
            Self::Paving => crate::icons::Icon::Extrude,
            Self::Ramp => crate::icons::Icon::Ramp,
            Self::Beam => crate::icons::Icon::Extrude,
            Self::Column => crate::icons::Icon::Box,
            Self::Pedestal => crate::icons::Icon::Box,
            Self::Stair => crate::icons::Icon::Stairs,
            Self::ServiceEnvelope => crate::icons::Icon::Interference,
            Self::DrawingGuide => crate::icons::Icon::Page,
            Self::Plant => crate::icons::Icon::Plant,
            Self::Equipment => crate::icons::Icon::Box,
            Self::Panel => crate::icons::Icon::Box,
            Self::Cabinet => crate::icons::Icon::Cabinet,
            Self::WoodBox => crate::icons::Icon::OpenBox,
            Self::Paneling | Self::AttachedPaneling => crate::icons::Icon::Assistance,
            Self::Joint | Self::LooseTenon => crate::icons::Icon::Link,
            Self::Machining => crate::icons::Icon::Cut,
            Self::ShelfPins => crate::icons::Icon::ShelfPins,
            Self::FdmBridge => crate::icons::Icon::Link,
            Self::FdmSupport => crate::icons::Icon::ArrowUp,
            Self::Member => crate::icons::Icon::Box,
            Self::Frame => crate::icons::Icon::Box,
            Self::Connection => crate::icons::Icon::Cut,
            Self::Weld => crate::icons::Icon::Link,
            Self::WeldSchedule => crate::icons::Icon::Page,
            Self::Sheet => crate::icons::Icon::Page,
            Self::Advanced(kind) => match kind {
                AdvancedKind::Shell | AdvancedKind::Thickness => crate::icons::Icon::Shell,
                AdvancedKind::Sweep => crate::icons::Icon::Sweep,
                AdvancedKind::Loft => crate::icons::Icon::Loft,
                AdvancedKind::Draft => crate::icons::Icon::Draft,
                AdvancedKind::Mirror => crate::icons::Icon::Mirror,
                AdvancedKind::LinearPattern => crate::icons::Icon::LinearPattern,
                AdvancedKind::CircularPattern => crate::icons::Icon::CircularPattern,
            },
        }
    }
    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Extrude => &["ext", "extrusion"],
            Self::Box => &["cube", "add-box"],
            Self::Cylinder => &["cyl", "add-cylinder"],
            Self::Sphere => &["add-sphere"],
            Self::Thread => &["screw-thread", "tap-thread", "helical-thread"],
            Self::ScrewConnection => &["attach-screw", "fastener-connection"],
            Self::SurfaceStructure => &["surface-relief", "height-map"],
            Self::ProfileConnection => &[
                "profile-connector",
                "connect-profiles",
                "connect aluminum profiles",
            ],
            Self::Gear => &["spur-gear", "helical-gear", "herringbone-gear"],
            Self::MechanicalPart => &[
                "washer",
                "hex-nut",
                "bearing-envelope",
                "machine screw",
                "create screw",
                "wood-hardware",
                "screw-hardware",
                "configure screw / hardware",
            ],
            Self::Revolve => &["rev", "lathe"],
            Self::Boolean => &["combine", "body-operation"],
            Self::Split => &["split-body", "inside-outside"],
            Self::Move => &["place", "move-body", "rotate-body"],
            Self::Copy => &["copy-body", "instance-copy"],
            Self::Align => &["align-body", "mate", "align-part"],
            Self::Scale => &["scale-body", "resize-solid"],
            Self::EdgeTreatment => &["fillet", "chamfer", "edge"],
            Self::Wall => &["walls", "architectural-wall", "doors-windows"],
            Self::Fence => &["draw-fence", "fence-posts", "pickets", "railing"],
            Self::Door => &["place-door", "wall-door"],
            Self::Window => &["add-window", "place-window", "wall-window"],
            Self::Cutout => &["wall-cutout", "chase", "wall-chase"],
            Self::Level => &["levels"],
            Self::Paving => &["walkway", "driveway", "paving"],
            Self::Ramp => &["access ramp", "vehicle ramp"],
            Self::Slab => &["slab", "floor slab"],
            Self::CurtainWall => &["curtain wall"],
            Self::Beam | Self::Column | Self::Ceiling | Self::Roof => &[],
            Self::Pedestal => &[],
            Self::Stair => &["stair", "staircase"],
            Self::ServiceEnvelope => &["envelope", "service envelope"],
            Self::DrawingGuide => &["drawing guide"],
            Self::Plant => &["tree", "shrub", "landscape", "garden"],
            Self::Equipment => &["sanitary", "appliance"],
            Self::WoodBox => &["wood box", "drawer box", "six-face box"],
            Self::Paneling => &[
                "paneling assistant",
                "wall panel layout",
                "tongue and groove",
            ],
            Self::AttachedPaneling => &["define paneling"],
            Self::Cabinet => &["carcass", "shelf", "add cabinet", "cabinet generator"],
            Self::Panel => &["board", "edge-banding"],
            Self::Joint => &["finger-joint", "box-joint", "miter-joint", "butt-joint"],
            Self::Machining => &["hardware-holes"],
            Self::ShelfPins => &["shelf-pins", "shelf-pin-holes", "system-32", "line-boring"],
            Self::LooseTenon => &["loose-tenon", "domino-joint", "floating-tenon", "mortise"],
            Self::FdmBridge => &["bridge", "sacrificial-bridge", "thin-bridge"],
            Self::FdmSupport => &["support", "removable-support", "print-support"],
            Self::Member => &[
                "member",
                "profile",
                "frame-member",
                "structural-member",
                "profile-member",
                "profile member",
                "line-8-member",
                "aluminum-profile",
            ],
            Self::Frame => &["metal-frame", "draw-frame", "tube-frame", "profile-frame"],
            Self::Connection => &["miter", "miter / cope", "member-butt", "notch", "end-cut"],
            Self::Weld => &["weld-definition", "weld-mark"],
            Self::WeldSchedule => &["weld-order", "weld sequence", "weld schedule"],
            Self::Sheet => &[
                "sheet-metal",
                "base-sheet",
                "sheet-part",
                "flange",
                "bend",
                "hem",
                "jog",
            ],
            Self::Advanced(kind) => match kind {
                AdvancedKind::Shell | AdvancedKind::Thickness => &["thickness", "hollow-body"],
                AdvancedKind::Sweep => &["sweep-body", "pipe-body"],
                AdvancedKind::Loft => &["loft-body"],
                AdvancedKind::Draft => &["draft-faces"],
                AdvancedKind::Mirror => &["mirror-body", "solid-mirror"],
                AdvancedKind::LinearPattern => &["array-body", "pattern-linear"],
                AdvancedKind::CircularPattern => &["polar-array-body", "pattern-circular"],
            },
        }
    }
    pub fn usage(self) -> &'static str {
        match self {
            Self::SurfaceStructure => {
                "Usage: surface-structure (pick planar faces, choose a pattern or import a grayscale PNG, then Preview and Apply)"
            }
            Self::ScrewConnection => {
                "Usage: screw-connection (choose mode, hardware stack and real receiving faces; Preview and Apply once)"
            }
            Self::ProfileConnection => {
                "Usage: profile-connection (choose connector family and two supported profile sites; Preview and Apply)"
            }
            Self::MechanicalPart => {
                "Usage: mechanical-part (choose a hardware family, configure dimensions, then Preview and Apply)"
            }
            Self::Gear => {
                "Usage: gear (choose family, module system, teeth, bore and clearance in the Inspector; Preview and Apply)"
            }
            Self::Thread => {
                "Usage: thread (choose a sourced or explicit custom profile, pitch, starts, representation and receiving Part in the Inspector; Preview and Apply)"
            }
            Self::Advanced(_) => {
                "Usage: choose explicit source geometry and controls in the Inspector, then Preview and Apply"
            }
            Self::Equipment => {
                "Usage: equipment (choose a catalog preset, set dimensions and floor, then place, Preview and Apply)"
            }
            Self::Plant => {
                "Usage: plant (choose tree or shrub, click the garden plane, configure height/spread, Preview and Apply)"
            }
            Self::Stair => {
                "Usage: stairs (choose a level, rise, run, width and risers; Preview and Apply)"
            }
            Self::Level => {
                "Usage: level (create or edit a level and its elevation, height and slab thickness)"
            }
            Self::Slab => "Usage: floor-slab (choose a level and draw or reuse a room outline)",
            Self::CurtainWall => {
                "Usage: curtain-wall (pick two points and set the grid and height)"
            }
            Self::Paving => {
                "Usage: paved-path (draw a route, set width and choose ground or end elevations)"
            }
            Self::Ramp => "Usage: ramp (place two points and choose elevations)",
            Self::Ceiling => {
                "Usage: ceiling (choose a room and height above floor or drop below slab)"
            }
            Self::Roof => {
                "Usage: roof (choose a level and footprint, then set pitch and uphill direction)"
            }
            Self::Beam => "Usage: beam (pick two endpoints and set the section)",
            Self::Column => "Usage: column (pick a center and set the height or top level)",
            Self::Pedestal => {
                "Usage: pedestal (choose a level, enter rectangle dimensions or pick a closed sketch outline, then Preview and Apply)"
            }
            Self::ServiceEnvelope => {
                "Usage: service-envelope (choose a Part or Instance and set its clearances)"
            }
            Self::DrawingGuide => {
                "Usage: drawing-guide (choose a floor plan, section or elevation and its view settings)"
            }
            Self::Machining => {
                "Usage: machining (choose a machining operation on a panel, or Drill on a solid rectangular batten, pick the face, then Preview and Apply)"
            }
            Self::ShelfPins => {
                "Usage: system32 (select cabinet sides or click their inside faces, set rows, pitch, limits, diameter and depth in the Inspector, then Preview and Apply)"
            }
            Self::LooseTenon => {
                "Usage: domino (select or click the two mating panels, set the tenon, spacing, mortise depths and fits in the Inspector, then Preview and Apply)"
            }
            Self::Joint => {
                "Usage: joint (select battens or choose panel pairs in the Inspector, choose an applicable joint, then Preview and Apply)"
            }
            Self::FdmBridge => {
                "Usage: fdm-bridge (pick two surface anchors on one or two Parts; set bar width and thickness; Preview and Apply)"
            }
            Self::FdmSupport => {
                "Usage: fdm-support (pick an underside footprint; set footprint size, base and top gap; Preview derives height before Apply)"
            }
            Self::Weld => {
                "Usage: weld (attach a weld to a member connection with mark, symbol, size, process and notes)"
            }
            Self::WeldSchedule => {
                "Usage: weld-list (review the suggested order and drag weld rows to reorder)"
            }
            Self::Connection => {
                "Usage: cope (choose miter, butt or cope, the two members and a gap in the Inspector; Preview and Apply)"
            }
            Self::Frame => {
                "Usage: frame (choose profile stock and placement, then click nodes or type lengths and turns in the Inspector; joints are made at every node; Preview and Apply)"
            }
            Self::Member => {
                "Usage: tube (choose profile stock, then a sketch whose lines become members or two points, and the section placement in the Inspector; Preview and Apply)"
            }
            Self::Panel => {
                "Usage: panel (build a carcass from an envelope or place a rectangular panel from panel stock in the Inspector, then Preview and Apply)"
            }
            Self::WoodBox => {
                "Usage: wood-box (choose panel stock, outside dimensions and individual faces; Preview and Apply)"
            }
            Self::Paneling => {
                "Usage: paneling (choose panel stock, enter the wall size, preview and apply)"
            }
            Self::AttachedPaneling => {
                "Usage: paneling-existing (select a panel, then edit its stock layout in 2D)"
            }
            Self::Cabinet => {
                "Usage: cabinet (set outside width, floor-to-top height, depth and toe clearance, then add individual shelves and choose fixed joinery or System 32 support; Preview and Apply)"
            }
            Self::Sheet => {
                "Usage: sheet (choose sheet stock, enter dimensions or start with a selected closed sketch area, then Preview and Apply. For a rectangular base, use Add flange afterward.)"
            }
            Self::Fence => {
                "Usage: fence (choose or define a post and infill construction, draw the run in the viewport, then Preview and Apply)"
            }
            Self::Wall => {
                "Usage: wall (choose a construction and route, then Preview and Apply. Use the dedicated Door and Window tools to place openings.)"
            }
            Self::Door | Self::Window => {
                "Usage: door / window-tool (click a wall face in the viewport or choose the wall, segment and offset, pick or define a type in the Inspector, then Preview and Apply)"
            }
            Self::Cutout => {
                "Usage: vertical-cutout (click a wall face or choose the wall, segment and offset, set the width and through or chase depth, then Preview and Apply)"
            }
            Self::EdgeTreatment => {
                "Usage: edge-treatment (choose Part edges, a Fillet radius or Chamfer distances/angle and explicit adjacent faces, then Preview and Apply)"
            }
            Self::Scale => {
                "Usage: scale (select Parts or Instances, set positive factors and a pivot, then drag or Preview and Apply)"
            }
            Self::Align => {
                "Usage: align-body (select one moving object, choose source and target anchors, then Preview and Apply)"
            }
            Self::Move | Self::Copy => {
                "Usage: place / placed-copy (select Parts or Instances, set world translation and pivot/axis, then Preview and Apply)"
            }
            Self::Extrude => {
                "Usage: extrude (select closed sketch areas, open the controls, then Preview and Apply)"
            }
            Self::Box => "Usage: box X Y Z WIDTH LENGTH HEIGHT [xy|xz|yz] [ROTATION] [UNIT]",
            Self::Cylinder => "Usage: cylinder X Y Z RADIUS HEIGHT [xy|xz|yz] [ROTATION] [UNIT]",
            Self::Sphere => "Usage: sphere X Y Z RADIUS [UNIT]",
            Self::Revolve => {
                "Usage: revolve (select closed sketch areas, choose an axis in the Inspector, then Preview and Apply)"
            }
            Self::Boolean => {
                "Usage: boolean (choose separate targets and tools in the Inspector, then Preview and Apply)"
            }
            Self::Split => {
                "Usage: split (select Targets and a separate model or plane in Splitting tool; Enter changes field, then executes after validation)"
            }
        }
    }
    pub fn requirements(self) -> &'static str {
        match self {
            Self::SurfaceStructure => {
                "Requires up to four named planar faces of one current Part and native modeling."
            }
            Self::ScrewConnection => {
                "Requires current native receiving geometry and complete source-specific hardware/installation inputs; no guessed usable thread or wood point."
            }
            Self::ProfileConnection => {
                "Requires current native item Line 8 40 × 40 members. The connector and required hardware must match the selected grooves or end."
            }
            Self::MechanicalPart => {
                "Requires native modeling and no pending edits. Supports washers, hex nuts, machine screws, wood screw envelopes and bearing mounting envelopes."
            }
            Self::Gear => {
                "Requires native modeling and no pending edits. Supports unshifted external spur, helical, continuous herringbone and gapped double-helical gears."
            }
            Self::Thread => {
                "Requires native modeling and no pending edits. Receiving cuts need a complete matching cylinder/cone or sufficient internal wall; a new shaft does not require a sketch."
            }
            Self::Advanced(AdvancedKind::Sweep | AdvancedKind::Loft) => {
                "Choose current closed sketch profiles and an explicitly ordered path or section list. Native Preview validates the resulting solid."
            }
            Self::Advanced(_) => {
                "Choose one current Part definition. Linked Instances follow its editable source; face-based tools capture native geometry explicitly. Patterns create a compound Part."
            }
            Self::Equipment => {
                "Requires native modeling and no pending edits. Generic apartment equipment uses explicit floor, wall and ceiling references."
            }
            Self::Plant => {
                "Requires native modeling and no pending edits. Place a generic tree or shrub graphically, using one retained source for 3D context and authored plan footprints."
            }
            Self::Level => {
                "Requires native modeling and no pending edits. Editing a level rebuilds its hosted geometry."
            }
            Self::CurtainWall | Self::Beam | Self::Column => {
                "Pick points on the active level or project plane and set the section."
            }
            Self::Slab | Self::Ceiling | Self::Roof | Self::Pedestal | Self::Stair => {
                "Requires native modeling, an existing level and no pending edits."
            }
            Self::Paving => "Draw an open route in plan with native modeling enabled.",
            Self::Ramp => "Draw an open route in plan with native modeling enabled.",
            Self::ServiceEnvelope => {
                "Requires an existing Part or Instance, native modeling and no pending edits."
            }
            Self::DrawingGuide => {
                "Requires native modeling and no pending edits. A floor plan guide needs at least one level."
            }
            Self::Machining => {
                "Requires rectangular panels and no pending edits. Cuts are modeled geometry, not CNC toolpaths."
            }
            Self::ShelfPins => {
                "Requires rectangular panels and no pending edits. Rows are blind holes on each panel's inside face; settings are project choices, not a hardware compatibility claim."
            }
            Self::LooseTenon => {
                "Requires two rectangular panels where one panel's edge lies flat on the other's face, and no pending edits. Modeled mortises and tenons, not toolpaths or a machine compatibility claim."
            }
            Self::Joint => {
                "Requires solid rectangular battens or compatible rectangular panel pairs, native modeling, and no pending edits."
            }
            Self::FdmBridge | Self::FdmSupport => {
                "Requires native modeling, a finished Part and no pending edits. Each aid is its own Part; the finished Part is not changed. No slicer, support generation or G-code."
            }
            Self::Weld => {
                "Requires native modeling, a member connection and no pending edits. Welds and sequences are documentation, not welding procedures or calculations."
            }
            Self::WeldSchedule => "Open the saved or suggested weld order for the current model.",
            Self::Connection => {
                "Requires native modeling, two weldment members and no pending edits. Cuts are derived from both members; unsupported joints are refused with a reason."
            }
            Self::Frame => {
                "Requires native modeling and no pending edits. Profile stock comes from Project → Materials or New profile stock…; joints a section cannot take are refused at the node."
            }
            Self::Member => {
                "Requires native modeling, profile stock defined in Project → Materials and no pending edits. Members follow straight sketch lines or point pairs."
            }
            Self::Panel | Self::Cabinet | Self::WoodBox => {
                "Requires native modeling, panel stock defined in Project → Materials and no pending edits. Carcass panels are edited through their carcass."
            }
            Self::Paneling => {
                "Choose panel stock and enter the area to cover. Preview checks where panels meet before Apply."
            }
            Self::AttachedPaneling => "Define or edit the stock layout of an existing panel.",
            Self::Sheet => {
                "Create a flat sheet from dimensions or a selected closed sketch area. Requires native modeling, sheet stock from Project → Materials and no pending edits."
            }
            Self::Fence => {
                "Requires native modeling, project materials and no pending edits. Draw a flat open or closed run; Preview checks each post and infill member."
            }
            Self::Wall => {
                "Requires native modeling and no pending edits. Wall and opening types are created with the wall or reused from the project."
            }
            Self::Door | Self::Window => {
                "Requires an existing wall, native modeling and no pending edits. Places one opening of a reusable type at a segment offset; misfitting, top-reaching or overlapping openings are refused. Reopen an existing opening from the same tool to edit or remove it."
            }
            Self::Cutout => {
                "Requires an existing wall or floor slab, native modeling and no pending edits. Choose what it cuts: the full wall height, through the wall or as a chase from one face, and/or the floor slabs under it on a range of levels (shafts, floor penetrations). Cutouts that would split the wall or cross a slab edge are refused."
            }
            Self::EdgeTreatment => {
                "Select native edges of one Part definition. Sided Chamfer distances/angles use explicit adjacent face captures. Linked Instances follow the definition."
            }
            Self::Scale => {
                "Select current native Parts or Instances and finish pending edits. Positive scale factors change exact geometry; an Instance selection affects only that occurrence."
            }
            Self::Align => {
                "Select one current native Part or Instance. Anchors need exact named face frames, line/circle/plane axes, vertices or explicit datums."
            }
            Self::Move | Self::Copy => {
                "Select 1–128 current native Parts or Instances and finish pending edits. Placement changes use one native-validated transaction."
            }
            Self::Extrude | Self::Revolve => {
                "Select current closed areas in a sketch and finish pending edits. Native modeling must be available."
            }
            Self::Box | Self::Cylinder | Self::Sphere => {
                "Requires native modeling and no pending edits. A sketch is not required."
            }
            Self::Boolean => {
                "Requires at least two current native bodies and no pending edits. Targets and tools are chosen explicitly."
            }
            Self::Split => {
                "Choose one or more body targets and one separate plane or closed model. Finish pending edits first. Both resulting sides must be nonempty and connected."
            }
        }
    }
}

/// A tool instance and its current local inputs. A successful native preview
/// must carry this exact stamp before the form offers Apply. The host also
/// checks the source/session identity and native candidate receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormStamp {
    pub tool: EntityId,
    pub revision: u64,
}
impl FormStamp {
    fn new() -> Self {
        Self {
            tool: EntityId::new(),
            revision: 0,
        }
    }
    fn changed(&mut self) {
        if let Some(next) = self.revision.checked_add(1) {
            self.revision = next;
        } else {
            *self = Self::new();
        }
    }
}

/// Presentation of an independently owned native preview. This is not proof of
/// geometry validity; only the host holding the matching checked transaction
/// may publish Ready or handle Apply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewState<'a> {
    #[default]
    Idle,
    Pending {
        stamp: FormStamp,
    },
    Ready {
        stamp: FormStamp,
    },
    Failed {
        stamp: FormStamp,
        message: &'a str,
    },
}
impl PreviewState<'_> {
    fn ready(self, current: FormStamp) -> bool {
        matches!(self, Self::Ready { stamp } if stamp == current)
    }
}

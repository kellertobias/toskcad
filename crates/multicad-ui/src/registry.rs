//! Declarative workspace/ribbon catalog shared by buttons and command entry.
mod guide;
use crate::{
    icons::Icon, modeling::ModelingTool, sketch_editor::DrawTool, sketch_operations::OperationTool,
};
use eframe::egui::Color32;
pub(crate) const PROJECT_ACTIONS: [&str; 5] = ["apply", "discard", "preview", "undo", "redo"];
pub(crate) const FORCES_TAB: &str = "Forces";
pub(crate) const FORCE_TOOLS: [(&str, &str, Icon); 8] = [
    ("force-fix", "Fix part", Icon::SketchConstraint),
    ("force-link", "Connect rigidly", Icon::Link),
    ("force-adjustable", "Mark adjustable", Icon::Materials),
    ("force-adjust", "Adjust forces", Icon::Forces),
    ("force-balance", "Balance", Icon::Measure),
    ("force-connections", "Connections", Icon::Joint),
    ("force-deformation", "Deformation", Icon::Filled),
    ("force-table", "Load table", Icon::Grid),
];
pub(crate) fn force_tool(id: &str) -> bool {
    FORCE_TOOLS.iter().any(|entry| entry.0 == id)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mode {
    Parameters,
    Sketch,
    Model,
    Motion,
    Drawings,
    Render,
    Export,
}
impl Mode {
    pub const ALL: [Self; 5] = [
        Self::Parameters,
        Self::Model,
        Self::Motion,
        Self::Drawings,
        Self::Render,
    ];
    /// Internal Sketch and Export keep their command and saved-view identities.
    pub const WORKSPACES: [Self; 7] = [
        Self::Parameters,
        Self::Sketch,
        Self::Model,
        Self::Motion,
        Self::Drawings,
        Self::Render,
        Self::Export,
    ];
    pub fn top_level(self) -> Self {
        match self {
            Self::Sketch => Self::Model,
            Self::Export => Self::Parameters,
            mode => mode,
        }
    }
    pub fn from_stored_name(name: &str) -> Option<Self> {
        if name == "Parameters" {
            return Some(Self::Parameters);
        }
        if name == "Motion" {
            return Some(Self::Motion);
        }
        Self::WORKSPACES
            .into_iter()
            .find(|mode| mode.title() == name)
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Parameters => "Project",
            Self::Sketch => "Sketch",
            Self::Model => "Model",
            Self::Motion => "Simulation",
            Self::Drawings => "Drawings",
            Self::Render => "Render",
            Self::Export => "Export",
        }
    }
    pub fn display_title(self) -> &'static str {
        crate::localization::text(self.title())
    }
    pub fn color(self) -> Color32 {
        match self {
            Self::Parameters => Color32::from_rgb(108, 73, 160),
            Self::Sketch => Color32::from_rgb(28, 113, 119),
            Self::Model => Color32::from_rgb(34, 98, 171),
            Self::Motion => Color32::from_rgb(28, 113, 119),
            Self::Drawings => Color32::from_rgb(172, 91, 18),
            Self::Render => Color32::from_rgb(146, 65, 110),
            Self::Export => Color32::from_rgb(53, 114, 65),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    KeyboardShortcuts,
    Measure,
    Parameter,
    Apply,
    Discard,
    Preview,
    Undo,
    Redo,
    Save,
    SaveAs,
    ExportViewportPng,
    CloseProject,
    Import,
    ImportSource,
    ImportArtwork,
    RecoverProjects,
    /// Gallery of bundled example projects (CAD-186).
    Examples,
    RecoverySnapshot,
    Open,
    New,
    NewWindow,
    NewSketch,
    Engraving,
    Draw(DrawTool),
    SketchOperation(OperationTool),
    External(crate::external_references::ExternalTool),
    Modeling(ModelingTool),
    EquipmentPreset(multicad_core::equipment::Kind),
    PlantPreset(multicad_core::plants::PlantKind),
    WoodPreset(crate::wood_navigation::Preset),
    ArchitectureCategory(crate::architecture_navigation::Category),
    ArchitectureParent,
    /// Boolean form preset to Join, Subtract (Cut) or Intersect.
    BooleanOperation(multicad_core::model::Operation),
    Assembly(crate::assembly::AssemblyTool),
    Transfer,
    SheetFlange,
    SheetMarks,
    SheetFasteners,
    SheetView,
    Construction,
    /// End the active sketch drawing or edit tool and select geometry (CAD-412).
    SketchSelect,
    Dimension,
    FinishSketch,
    AbortSketch,
    FinishCurve,
    Drawing(crate::drawings::DrawingTool),
    Export(crate::exchange::ExportTool),
    Print(crate::print::PrintTool),
    Delete,
    Mode(Mode),
    Extension(&'static str),
}
#[derive(Clone, Copy)]
pub struct Tool {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: Icon,
    pub action: Command,
    pub aliases: &'static [&'static str],
}
impl Tool {
    pub fn display_label(&self) -> &'static str {
        let language = crate::localization::current();
        if self.id == "wood-box" && language == crate::localization::Language::German {
            language.text("Wood box")
        } else {
            language.text(self.label)
        }
    }
}
#[derive(Clone)]
pub struct RibbonTab {
    pub title: &'static str,
    pub tools: Vec<&'static str>,
    pub requires_active_sketch: bool,
}
impl RibbonTab {
    pub fn display_title(&self) -> &'static str {
        crate::localization::text(self.title)
    }
    pub(crate) fn uses_tool_strip(&self, mode: Mode) -> bool {
        !matches!((mode, self.title), (Mode::Parameters, "General" | "Export"))
    }
}
#[derive(Clone)]
pub struct Workspace {
    pub mode: Mode,
    pub tabs: Vec<RibbonTab>,
}
pub struct Registry {
    pub tools: Vec<Tool>,
    pub workspaces: Vec<Workspace>,
}
pub(crate) const METAL_TITLE: &str = "Metal";
pub(crate) const METAL_GROUPS: [(&str, &[&str]); 3] = [
    (
        "Sheet metal",
        &["sheet", "sheet-flange", "sheet-marks", "fastener"],
    ),
    ("Profiles", &["tube", "cope"]),
    ("Weld", &["weld-joint", "weld-list"]),
];

/// Canonical title for persisted workspaces with older names.
pub fn canonical_workbench_title(mode: Mode, title: &str) -> &str {
    if mode == Mode::Model && matches!(title, "FDM" | "FDM aids") {
        "Other"
    } else if mode == Mode::Model && title == "Relationships" {
        "Relations"
    } else if mode == Mode::Model && matches!(title, "Sheet metal" | "Weld") {
        METAL_TITLE
    } else if mode == Mode::Parameters && title == "Common" {
        "Parameters"
    } else {
        title
    }
}
fn command_home(command: Command) -> Option<(Mode, &'static str)> {
    match command {
        Command::Extension("materials") => Some((Mode::Parameters, "Materials")),
        Command::Extension("drawing-pdf") => Some((Mode::Drawings, "Common")),
        Command::Drawing(
            crate::drawings::DrawingTool::Text
            | crate::drawings::DrawingTool::Dimension
            | crate::drawings::DrawingTool::DraftDimension
            | crate::drawings::DrawingTool::Leader
            | crate::drawings::DrawingTool::Table
            | crate::drawings::DrawingTool::ScheduleTable,
        ) => Some((Mode::Drawings, "Common")),
        Command::Extension("duplicate") => Some((Mode::Model, "Common")),
        Command::Extension("place-project" | "include-file") => Some((Mode::Model, "Relations")),
        Command::SheetFlange
        | Command::SheetMarks
        | Command::SheetFasteners
        | Command::SheetView => Some((Mode::Model, METAL_TITLE)),
        Command::Modeling(ModelingTool::MechanicalPart) => Some((Mode::Model, "Mechanical")),
        Command::WoodPreset(_)
        | Command::Modeling(
            ModelingTool::Panel
            | ModelingTool::Cabinet
            | ModelingTool::WoodBox
            | ModelingTool::Paneling
            | ModelingTool::AttachedPaneling
            | ModelingTool::Machining
            | ModelingTool::Joint
            | ModelingTool::LooseTenon
            | ModelingTool::ShelfPins,
        ) => Some((Mode::Model, "Wood")),
        Command::EquipmentPreset(_)
        | Command::PlantPreset(_)
        | Command::ArchitectureCategory(_)
        | Command::Extension("ground")
        | Command::ArchitectureParent => Some((Mode::Model, "Architecture")),
        Command::Modeling(tool) if tool.is_architecture() => Some((Mode::Model, "Architecture")),
        _ => None,
    }
}
fn visible_command(command: Command) -> Command {
    match command {
        Command::WoodPreset(crate::wood_navigation::Preset::Hardware) => {
            Command::Modeling(ModelingTool::MechanicalPart)
        }
        _ => command,
    }
}
impl Default for Registry {
    fn default() -> Self {
        let tools = vec![
            Tool {
                id: "cutaway",
                label: "Section view",
                icon: Icon::Keyboard,
                action: Command::Extension("cutaway"),
                aliases: &[],
            },
            Tool {
                id: "at",
                label: "Position equipment or plant",
                icon: Icon::Keyboard,
                action: Command::Extension("at"),
                aliases: &[],
            },
            Tool {
                id: "mcp-history",
                label: "MCP history",
                icon: Icon::Keyboard,
                action: Command::Extension("mcp-history"),
                aliases: &[],
            },
            Tool {
                id: "add-to-library",
                label: "Add to Library",
                icon: Icon::Keyboard,
                action: Command::Extension("add-to-library"),
                aliases: &[],
            },
            Tool {
                id: "export-all",
                label: "Export all",
                icon: Icon::Keyboard,
                action: Command::Extension("export-all"),
                aliases: &[],
            },
            Tool {
                id: "project-image",
                label: "Project preview image",
                icon: Icon::Keyboard,
                action: Command::Extension("project-image"),
                aliases: &[],
            },
            Tool {
                id: "camera",
                label: "Adjust the model camera",
                icon: Icon::Keyboard,
                action: Command::Extension("camera"),
                aliases: &[],
            },
            Tool {
                id: "paper",
                label: "Place a drawing item",
                icon: Icon::Keyboard,
                action: Command::Extension("paper"),
                aliases: &[],
            },
            Tool {
                id: "path",
                label: "Enter model path coordinates",
                icon: Icon::Keyboard,
                action: Command::Extension("path"),
                aliases: &[],
            },
            Tool {
                id: "choose",
                label: "Select a menu option",
                icon: Icon::Keyboard,
                action: Command::Extension("choose"),
                aliases: &[],
            },
            Tool {
                id: "set",
                label: "Set an input value",
                icon: Icon::Keyboard,
                action: Command::Extension("set"),
                aliases: &[],
            },
            Tool {
                id: "press",
                label: "Activate a control",
                icon: Icon::Keyboard,
                action: Command::Extension("press"),
                aliases: &[],
            },
            Tool {
                id: "controls",
                label: "Inspect current controls",
                icon: Icon::Keyboard,
                action: Command::Extension("controls"),
                aliases: &[],
            },
            Tool {
                id: "list",
                label: "List project and geometry IDs",
                icon: Icon::Keyboard,
                action: Command::Extension("list"),
                aliases: &[],
            },
            Tool {
                id: "use-project",
                label: "Activate open project",
                icon: Icon::Keyboard,
                action: Command::Extension("use-project"),
                aliases: &[],
            },
            Tool {
                id: "open-sketch",
                label: "Edit named sketch",
                icon: Icon::Keyboard,
                action: Command::Extension("open-sketch"),
                aliases: &[],
            },
            Tool {
                id: "pick",
                label: "Select by name or ID",
                icon: Icon::Keyboard,
                action: Command::Extension("pick"),
                aliases: &[],
            },
            Tool {
                id: "edit-feature",
                label: "Edit applied feature",
                icon: Icon::Keyboard,
                action: Command::Extension("edit-feature"),
                aliases: &[],
            },
            Tool {
                id: "constrain",
                label: "Preview a sketch constraint",
                icon: Icon::Keyboard,
                action: Command::Extension("constrain"),
                aliases: &[],
            },
            Tool {
                id: "commands",
                label: "List commands",
                icon: Icon::Keyboard,
                action: Command::Extension("commands"),
                aliases: &[],
            },
            Tool {
                id: "help",
                label: "Command help",
                icon: Icon::Keyboard,
                action: Command::Extension("help"),
                aliases: &[],
            },
            Tool {
                id: "measure",
                label: "Measure",
                icon: Icon::Measure,
                action: Command::Measure,
                aliases: &["measure", "distance"],
            },
            Tool {
                id: "shortcuts",
                label: "Keyboard shortcuts",
                icon: Icon::Keyboard,
                action: Command::KeyboardShortcuts,
                aliases: &["shortcuts", "keys"],
            },
            Tool {
                id: "parameter",
                label: "Set parameter",
                icon: Icon::New,
                action: Command::Parameter,
                aliases: &["param"],
            },
            Tool {
                id: "apply",
                label: "Apply and Rebuild",
                icon: Icon::Save,
                action: Command::Apply,
                aliases: &["apply", "rebuild"],
            },
            Tool {
                id: "discard",
                label: "Discard Edit",
                icon: Icon::Undo,
                action: Command::Discard,
                aliases: &["discard", "cancel"],
            },
            Tool {
                id: "preview",
                label: "Preview",
                icon: Icon::Box,
                action: Command::Preview,
                aliases: &["preview"],
            },
            Tool {
                id: "undo",
                label: "Undo",
                icon: Icon::Undo,
                action: Command::Undo,
                aliases: &["undo"],
            },
            Tool {
                id: "redo",
                label: "Redo",
                icon: Icon::Redo,
                action: Command::Redo,
                aliases: &["redo"],
            },
            Tool {
                id: "save",
                label: "Save",
                icon: Icon::Save,
                action: Command::Save,
                aliases: &["save"],
            },
            Tool {
                id: "save-as",
                label: "Save project as",
                icon: Icon::Save,
                action: Command::SaveAs,
                aliases: &["saveas"],
            },
            Tool {
                id: "viewport-png",
                label: "Export viewport PNG",
                icon: Icon::Save,
                action: Command::ExportViewportPng,
                aliases: &["viewport-png"],
            },
            Tool {
                id: "close-project",
                label: "Close Project",
                icon: Icon::Page,
                action: Command::CloseProject,
                aliases: &["close-project"],
            },
            Tool {
                id: "import-source",
                label: "Import source snapshot",
                icon: Icon::Page,
                action: Command::ImportSource,
                aliases: &["import-snapshot"],
            },
            Tool {
                id: "recover-projects",
                label: "Recover projects",
                icon: Icon::Page,
                action: Command::RecoverProjects,
                aliases: &["recover"],
            },
            Tool {
                id: "examples",
                label: "Examples",
                icon: Icon::Page,
                action: Command::Examples,
                aliases: &["example", "demo", "sample", "gallery"],
            },
            Tool {
                id: "recovery-snapshot",
                label: "Create recovery snapshot",
                icon: Icon::Save,
                action: Command::RecoverySnapshot,
                aliases: &["checkpoint"],
            },
            Tool {
                id: "open",
                label: "Open",
                icon: Icon::Page,
                action: Command::Open,
                aliases: &["open"],
            },
            Tool {
                id: "new",
                label: "New document",
                icon: Icon::New,
                action: Command::New,
                aliases: &["new"],
            },
            Tool {
                id: "new-window",
                label: "New window",
                icon: Icon::New,
                action: Command::NewWindow,
                aliases: &["window"],
            },
            Tool {
                id: "script-generator",
                label: "Script",
                icon: Icon::Keyboard,
                action: Command::Extension("script-generator"),
                aliases: &["script", "generator", "javascript", "typescript"],
            },
            Tool {
                id: "sketch-3d",
                label: "3D Sketch",
                icon: Icon::Sketch,
                action: Command::Extension("sketch-3d"),
                aliases: &["3d-sketch"],
            },
            Tool {
                id: "new-sketch",
                label: "Add Sketch",
                icon: Icon::Sketch,
                action: Command::NewSketch,
                aliases: &["start", "new-sketch", "add-sketch", "sketch"],
            },
            Tool {
                id: "import",
                label: "Import",
                icon: Icon::Page,
                action: Command::Import,
                aliases: &["import-file"],
            },
            Tool {
                id: "import-artwork",
                label: "Import DXF/SVG",
                icon: Icon::Page,
                action: Command::ImportArtwork,
                aliases: &["import-artwork", "dxf", "svg"],
            },
            Tool {
                id: "place-from-file",
                label: "Place from file",
                icon: Icon::Page,
                action: Command::Extension("place-from-file"),
                aliases: &[
                    "place-stl",
                    "place-3mf",
                    "place-obj",
                    "place obj",
                    "place stl",
                    "place 3mf",
                    "mesh reference",
                ],
            },
            Tool {
                id: "place-project",
                label: "Place project",
                icon: Icon::Page,
                action: Command::Extension("place-project"),
                aliases: &[],
            },
            Tool {
                id: "include-file",
                label: "Include file",
                icon: Icon::OpenBox,
                action: Command::Extension("include-file"),
                aliases: &["include project", "merge project"],
            },
            Tool {
                id: "sketch-select",
                label: "Select",
                icon: Icon::Select,
                action: Command::SketchSelect,
                aliases: &["select"],
            },
            Tool {
                id: "construction",
                label: "Construction",
                icon: Icon::Construction,
                action: Command::Construction,
                aliases: &["construction"],
            },
            Tool {
                id: "finish-sketch",
                label: "Finish sketch",
                icon: Icon::Save,
                action: Command::FinishSketch,
                aliases: &["finish"],
            },
            Tool {
                id: "abort-sketch",
                label: "Abort",
                icon: Icon::Undo,
                action: Command::AbortSketch,
                aliases: &["abort"],
            },
            Tool {
                id: "finish-curve",
                label: "Finish curve",
                icon: Icon::Spline,
                action: Command::FinishCurve,
                aliases: &["endcurve"],
            },
            Tool {
                id: "delete",
                label: "Delete",
                icon: Icon::Cut,
                action: Command::Delete,
                aliases: &["delete"],
            },
            Tool {
                id: "dimension",
                label: "Dimension",
                icon: Icon::Measure,
                action: Command::Dimension,
                aliases: &["dim"],
            },
        ];
        let mut registry = Self {
            tools,
            workspaces: vec![],
        };
        for tool in DrawTool::ALL {
            registry.tools.push(Tool {
                id: tool.id(),
                label: tool.label(),
                icon: tool.icon(),
                action: Command::Draw(tool),
                aliases: tool.aliases(),
            });
        }
        for tool in OperationTool::ALL {
            registry.tools.push(Tool {
                id: tool.id(),
                label: tool.label(),
                icon: tool.icon(),
                action: Command::SketchOperation(tool),
                aliases: tool.aliases(),
            });
        }
        for tool in crate::external_references::ExternalTool::ALL {
            registry.tools.push(Tool {
                id: tool.id(),
                label: tool.label(),
                icon: tool.icon(),
                action: Command::External(tool),
                aliases: tool.aliases(),
            });
        }
        for tool in ModelingTool::ALL
            .into_iter()
            .filter(|tool| *tool != ModelingTool::Frame)
        {
            registry.tools.push(Tool {
                id: tool.id(),
                label: tool.label(),
                icon: tool.icon(),
                action: Command::Modeling(tool),
                aliases: tool.aliases(),
            });
        }
        registry.tools.push(Tool {
            id: "place-hardware",
            label: "Place hardware",
            icon: Icon::Library,
            action: Command::Extension("place-hardware"),
            aliases: &["wood-library"],
        });
        for (id, label, operation, aliases) in BOOLEAN_OPERATIONS {
            registry.tools.push(Tool {
                id,
                label,
                icon: Icon::Boolean,
                action: Command::BooleanOperation(operation),
                aliases,
            });
        }
        for tool in crate::assembly::AssemblyTool::ALL {
            registry.tools.push(Tool {
                id: tool.id(),
                label: tool.label(),
                icon: tool.icon(),
                action: Command::Assembly(tool),
                aliases: tool.aliases(),
            });
        }
        registry.tools.push(Tool {
            id: "transfer",
            label: "Transfer features",
            icon: Icon::Transfer,
            action: Command::Transfer,
            aliases: &["derive-holes", "transfer-holes", "project-cutouts"],
        });
        for mode in Mode::ALL.into_iter().chain([Mode::Export]) {
            registry.tools.push(Tool {
                // "Motion" in saved workspaces is handled by Mode::from_stored_name.
                // In the command line, "motion" starts Joint motion.
                id: match mode {
                    Mode::Parameters => "Parameters",
                    _ => mode.title(),
                },
                label: mode.title(),
                icon: Icon::Page,
                action: Command::Mode(mode),
                aliases: match mode {
                    Mode::Parameters => &["project-mode", "parameters", "params"],
                    Mode::Sketch => unreachable!("contextual Model editor"),
                    Mode::Motion => &["motion-mode", "simulation", "simulation-mode"],
                    Mode::Model => &["model"],
                    Mode::Drawings => &["drawings"],
                    Mode::Render => &["render-mode"],
                    Mode::Export => &["export"],
                },
            });
        }
        for tool in crate::drawings::DrawingTool::ALL {
            registry.tools.push(Tool {
                id: tool.id(),
                label: tool.label(),
                icon: tool.icon(),
                action: Command::Drawing(tool),
                aliases: tool.aliases(),
            });
        }
        for tool in crate::exchange::ExportTool::ALL {
            registry.tools.push(Tool {
                id: tool.id(),
                label: tool.label(),
                icon: tool.icon(),
                action: Command::Export(tool),
                aliases: tool.aliases(),
            });
        }
        registry.tools.push(Tool {
            id: "print-plate",
            label: "Add 3D print plate",
            icon: Icon::PrintPlate,
            action: Command::Extension("print-plate"),
            aliases: &["newprintplate", "Generate print plate"],
        });
        for tool in crate::print::PrintTool::ALL {
            registry.tools.push(Tool {
                id: tool.id(),
                label: tool.label(),
                icon: tool.icon(),
                action: Command::Print(tool),
                aliases: tool.aliases(),
            });
        }
        registry.tools.push(Tool {
            id: "settings",
            label: "Settings",
            icon: Icon::Settings,
            action: Command::Extension("settings"),
            aliases: &[
                "preferences",
                "units",
                "inches",
                "millimeters",
                "workbenches",
            ],
        });
        for (id, label, icon, action, aliases) in [
            (
                "sheet-flange",
                "Add flange",
                Icon::SheetFlange,
                Command::SheetFlange,
                &["add-flange"][..],
            ),
            (
                "sheet-marks",
                "Welds & etching",
                Icon::SheetMarks,
                Command::SheetMarks,
                &["sheet-weld", "laser-etch", "laser-mark", "sheet-seam"][..],
            ),
            (
                "fastener",
                "Attached fasteners",
                Icon::SheetFasteners,
                Command::SheetFasteners,
                &["sheet-hardware"][..],
            ),
            (
                "flat",
                "Fold/Unfold",
                Icon::SheetUnfold,
                Command::SheetView,
                &["unfold", "fold", "flat-pattern"][..],
            ),
        ] {
            registry.tools.push(Tool {
                id,
                label,
                icon,
                action,
                aliases,
            });
        }
        for (id, label, icon) in [
            ("duplicate", "Duplicate", Icon::Duplicate),
            ("symbol", "Create symbol", Icon::Library),
            ("library", "Symbol library", Icon::Library),
            ("cut-list", "Cut list", Icon::Page),
            ("materials", "Materials", Icon::Library),
            ("drawing-pdf", "Export as PDF", Icon::Export),
            ("render-background", "Background", Icon::Filled),
            ("render-cameras", "Cameras", Icon::Perspective),
            ("render-lights", "Lights", Icon::Light),
            ("render-surface", "Finishes", Icon::Materials),
            ("appearance", "Capture render view", Icon::Box),
            ("render-view", "Show render view", Icon::Box),
            ("blender", "Blender handoff", Icon::Export),
            ("import-step", "Import STEP", Icon::Page),
            ("import-kicad", "Import KiCad board", Icon::Page),
            ("import-update", "Update import", Icon::Page),
        ]
        .into_iter()
        .chain(FORCE_TOOLS)
        {
            registry.tools.push(Tool {
                id,
                label,
                icon,
                action: Command::Extension(id),
                aliases: if id == "drawing-pdf" {
                    &["drawingpdf", "export-drawing-pdf"]
                } else {
                    &[]
                },
            });
        }
        for (id, label, icon) in crate::materials::NEW_DEFINITIONS {
            registry.tools.push(Tool {
                id,
                label,
                icon,
                action: Command::Extension(id),
                aliases: &[],
            });
        }
        let tab = |title, tools: &[&'static str]| RibbonTab {
            title,
            tools: tools.to_vec(),
            requires_active_sketch: false,
        };
        registry
            .tools
            .extend(crate::architecture_navigation::tools());
        registry.tools.extend(crate::wood_navigation::tools());
        registry.workspaces = vec![
            Workspace {
                mode: Mode::Parameters,
                tabs: vec![
                    tab("General", &[]),
                    tab("Parameters", &PROJECT_ACTIONS),
                    tab(
                        "Materials",
                        &crate::materials::NEW_DEFINITIONS.map(|(id, ..)| id),
                    ),
                    tab("Export", &[]),
                ],
            },
            Workspace {
                mode: Mode::Sketch,
                tabs: vec![
                    tab(
                        "Common",
                        &[
                            "sketch-select",
                            "rectangle",
                            "line",
                            "circle",
                            "arc",
                            "polyline",
                            "spline",
                            "construction",
                            "dimension",
                            "delete",
                        ],
                    ),
                    RibbonTab {
                        title: "Edit",
                        tools: OperationTool::ALL
                            .into_iter()
                            .map(OperationTool::id)
                            .collect(),
                        requires_active_sketch: true,
                    },
                    RibbonTab {
                        title: "References",
                        tools: crate::external_references::ExternalTool::ALL
                            .into_iter()
                            .map(|tool| tool.id())
                            .chain(["preview", "apply", "discard"])
                            .collect(),
                        requires_active_sketch: true,
                    },
                    tab(
                        "Room",
                        &["wall", "door", "window-tool", "vertical-cutout", "level"],
                    ),
                ],
            },
            Workspace {
                mode: Mode::Model,
                tabs: vec![
                    RibbonTab {
                        title: "Common",
                        tools: ModelingTool::ALL
                            .into_iter()
                            .filter(|tool| {
                                !tool.is_architecture()
                                    && !matches!(
                                        tool,
                                        ModelingTool::Copy
                                            | ModelingTool::Thread
                                            | ModelingTool::Gear
                                            | ModelingTool::MechanicalPart
                                            | ModelingTool::ScrewConnection
                                            | ModelingTool::ProfileConnection
                                            | ModelingTool::Boolean
                                            | ModelingTool::Panel
                                            | ModelingTool::Cabinet
                                            | ModelingTool::WoodBox
                                            | ModelingTool::Paneling
                                            | ModelingTool::AttachedPaneling
                                            | ModelingTool::Joint
                                            | ModelingTool::Machining
                                            | ModelingTool::ShelfPins
                                            | ModelingTool::LooseTenon
                                            | ModelingTool::FdmBridge
                                            | ModelingTool::FdmSupport
                                            | ModelingTool::SurfaceStructure
                                            | ModelingTool::Member
                                            | ModelingTool::Frame
                                            | ModelingTool::Connection
                                            | ModelingTool::Weld
                                            | ModelingTool::WeldSchedule
                                            | ModelingTool::Sheet
                                    )
                            })
                            .map(ModelingTool::id)
                            .chain(BOOLEAN_OPERATIONS.map(|(id, ..)| id))
                            .chain(["duplicate", "symbol"])
                            .collect(),
                        requires_active_sketch: false,
                    },
                    RibbonTab {
                        title: "Architecture",
                        tools: crate::architecture_navigation::tab_tools(),
                        requires_active_sketch: false,
                    },
                    RibbonTab {
                        title: "Wood",
                        tools: crate::wood_navigation::tab_tools(),
                        requires_active_sketch: false,
                    },
                    RibbonTab {
                        title: METAL_TITLE,
                        tools: METAL_GROUPS
                            .into_iter()
                            .flat_map(|(_, tools)| tools.iter().copied())
                            .collect(),
                        requires_active_sketch: false,
                    },
                    tab(
                        "Mechanical",
                        &[
                            "thread",
                            "gear",
                            "mechanical-part",
                            "place-hardware",
                            "screw-connection",
                            "profile-connection",
                        ],
                    ),
                    tab("Other", &["fdm-bridge", "fdm-support", "surface-structure"]),
                    tab(
                        "Relations",
                        &["place-project", "include-file", "align", "transfer"],
                    ),
                ],
            },
            Workspace {
                mode: Mode::Motion,
                tabs: vec![
                    RibbonTab {
                        title: "Motion",
                        tools: crate::assembly::AssemblyTool::ALL
                            .into_iter()
                            .filter(|tool| tool.motion_workspace())
                            .map(|tool| tool.id())
                            .collect(),
                        requires_active_sketch: false,
                    },
                    tab(FORCES_TAB, &FORCE_TOOLS.map(|tool| tool.0)),
                ],
            },
            Workspace {
                mode: Mode::Drawings,
                tabs: vec![
                    tab(
                        "Common",
                        &[
                            "drawing-add-view",
                            "drawing-detail",
                            "drawing-standard-views",
                            "drawing-section",
                            "drawing-note",
                            "drawing-dimension",
                            "draft-dimension",
                            "drawing-leader",
                            "drawing-table",
                            "drawing-schedule",
                            "sheet-page",
                            "page-setup",
                            "page-duplicate",
                            "page-earlier",
                            "page-later",
                            "page-remove",
                            "drawing-new",
                            "drawing-pdf",
                            "page-apply",
                            "page-discard",
                            "drawing-projection",
                        ],
                    ),
                    tab(
                        "Drafting",
                        &["draft-line", "draft-circle", "draft-arc", "draft-hatch"],
                    ),
                ],
            },
            Workspace {
                mode: Mode::Render,
                tabs: vec![tab(
                    "Scene",
                    &[
                        "render-background",
                        "render-cameras",
                        "render-lights",
                        "render-surface",
                    ],
                )],
            },
            Workspace {
                mode: Mode::Export,
                tabs: vec![
                    tab(
                        "Common",
                        &[
                            "export-set",
                            "export-sheet-step",
                            "print-plate",
                            "export-run",
                            "export-cancel",
                            "export-schedule-csv",
                        ],
                    ),
                    tab(
                        "Print",
                        &["export-set", "print-plate", "print-write", "print-cancel"],
                    ),
                ],
            },
        ];
        // Drawing modes follow their default tool on Sketch → Common; the
        // ribbon groups each family under one menu.
        if let Some(common) = registry
            .workspaces
            .iter_mut()
            .find(|w| w.mode == Mode::Sketch)
            .and_then(|w| w.tabs.iter_mut().find(|t| t.title == "Common"))
        {
            for family in [
                &DrawTool::RECTANGLE_MODES[..],
                &DrawTool::CIRCLE_MODES[..],
                &[
                    DrawTool::Spline,
                    DrawTool::Fillet,
                    DrawTool::Chamfer,
                    DrawTool::Text,
                ][..],
            ] {
                let base = family[0].id();
                let mut at = common
                    .tools
                    .iter()
                    .position(|id| *id == base)
                    .map_or(common.tools.len(), |i| i + 1);
                for mode in &family[1..] {
                    if !common.tools.contains(&mode.id()) {
                        common.tools.insert(at, mode.id());
                        at += 1;
                    }
                }
            }
        }
        registry
    }
}
/// Ribbon Boolean menu entries; each opens the Boolean form preset to an
/// implemented native operation.
pub const BOOLEAN_OPERATIONS: [(&str, &str, multicad_core::model::Operation, &[&str]); 3] = [
    (
        "boolean-join",
        "Join",
        multicad_core::model::Operation::Join,
        &["join", "union", "join-bodies"],
    ),
    (
        "boolean-subtract",
        "Subtract",
        multicad_core::model::Operation::Cut,
        &["subtract", "subtract-bodies"],
    ),
    (
        "boolean-intersect",
        "Intersect",
        multicad_core::model::Operation::Intersect,
        &["intersect-bodies"],
    ),
];
impl Registry {
    pub fn tool(&self, id: &str) -> Option<&Tool> {
        self.tools.iter().find(|t| t.id == id)
    }
    pub fn resolve(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|t| {
            t.id.eq_ignore_ascii_case(name)
                || t.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
        })
    }
    /// A replayable token for an invocation through the UI.
    pub(crate) fn command_name(&self, command: Command) -> Option<&'static str> {
        self.tools
            .iter()
            .find(|tool| {
                tool.action == command
                    && self
                        .resolve(tool.id)
                        .is_some_and(|resolved| resolved.action == command)
            })
            .map(|tool| tool.id)
    }
    /// Extend a partial first token using names the normal parser accepts.
    /// Context is supplied by the UI and is never part of command parsing.
    pub(crate) fn complete(
        &self,
        prefix: &str,
        priority: impl Fn(Command) -> Option<u8>,
    ) -> Option<&'static str> {
        if prefix.is_empty() || prefix.contains(char::is_whitespace) {
            return None;
        }
        let prefix = prefix.to_ascii_lowercase();
        let extends = |name: &str| name.len() > prefix.len() && name.starts_with(&prefix);
        if let Some(exact) = self.resolve(&prefix) {
            return priority(exact.action)
                .filter(|_| extends(exact.id))
                .map(|_| exact.id);
        }

        let mut matches: Vec<_> = self
            .tools
            .iter()
            .filter_map(|tool| {
                let name = if extends(tool.id) {
                    tool.id
                } else {
                    tool.aliases
                        .iter()
                        .copied()
                        .filter(|alias| !alias.contains(char::is_whitespace) && extends(alias))
                        .min_by_key(|alias| (alias.len(), *alias))?
                };
                Some((priority(tool.action)?, tool.action, name))
            })
            .collect();
        let nearest = matches.iter().map(|(rank, _, _)| *rank).min()?;
        matches.retain(|(rank, _, _)| *rank == nearest);
        let (_, action, base) = *matches
            .iter()
            .min_by_key(|(_, _, name)| (name.len(), *name))?;
        // A ribbon family can offer an explicit default such as Rectangle.
        // Unrelated commands with a common prefix are still ambiguous.
        let family: &[_] = match action {
            Command::Draw(DrawTool::Rectangle) => &DrawTool::RECTANGLE_MODES,
            Command::Draw(DrawTool::Circle) => &DrawTool::CIRCLE_MODES,
            _ => &[],
        };
        matches
            .iter()
            .all(|(_, candidate, _)| {
                *candidate == action
                    || matches!(candidate, Command::Draw(tool) if family.contains(tool))
            })
            .then_some(base)
    }
    /// Tools matching `query` by id, label, alias or workbench, followed by the
    /// workflows that write an output format it names (CAD-157).
    pub fn search(&self, query: &str) -> Vec<&Tool> {
        let query = query.trim().to_lowercase();
        let mut found: Vec<&Tool> = self
            .tools
            .iter()
            .filter(|tool| {
                query.is_empty()
                    || tool.id.to_lowercase().contains(&query)
                    || tool.label.to_lowercase().contains(&query)
                    || tool.display_label().to_lowercase().contains(&query)
                    || (tool.id == "drawing-add-view" && query == "add view")
                    || tool
                        .aliases
                        .iter()
                        .any(|alias| alias.to_lowercase().contains(&query))
                    || self.workspaces.iter().any(|workspace| {
                        workspace.tabs.iter().any(|tab| {
                            (tab.title.to_lowercase().contains(&query)
                                || tab.display_title().to_lowercase().contains(&query))
                                && tab.tools.contains(&tool.id)
                        })
                    })
            })
            .collect();
        for route in crate::tool_search::routes(&query) {
            for (id, _) in route.tools {
                if let Some(tool) = self.tool(id)
                    && !found.iter().any(|known| known.id == *id)
                {
                    found.push(tool);
                }
            }
        }
        // Prefer the visible name when a legacy command alias has the same word.
        let format_order: Vec<_> = crate::tool_search::routes(&query)
            .flat_map(|route| route.tools.iter().map(|(id, _)| *id))
            .collect();
        found.sort_by_key(|tool| {
            (
                !tool.label.eq_ignore_ascii_case(&query)
                    && tool.display_label().to_lowercase() != query,
                format_order
                    .iter()
                    .position(|id| *id == tool.id)
                    .unwrap_or(usize::MAX),
            )
        });
        found
    }
    /// Workspace and ribbon tab that offer `command`, for finder context.
    pub fn location(&self, command: Command) -> Option<(Mode, &'static str)> {
        let command = visible_command(command);
        match command {
            Command::Mode(Mode::Export)
            | Command::Export(_)
            | Command::Print(_)
            | Command::Extension("print-plate") => return Some((Mode::Parameters, "Export")),
            Command::Extension("appearance" | "render-view" | "blender" | "script-generator") => {
                return Some((Mode::Parameters, "General"));
            }
            _ => {}
        }
        if let Some((mode, title)) = command_home(command)
            && self.workspace(mode).tabs.iter().any(|tab| {
                tab.title == title
                    && tab
                        .tools
                        .iter()
                        .any(|id| self.tool(id).is_some_and(|tool| tool.action == command))
            })
        {
            return Some((mode, title));
        }
        self.workspaces.iter().find_map(|workspace| {
            workspace
                .tabs
                .iter()
                .find(|tab| {
                    tab.tools
                        .iter()
                        .any(|id| self.tool(id).is_some_and(|tool| tool.action == command))
                })
                .map(|tab| (workspace.mode, tab.title))
        })
    }
    /// Ribbon tab of `mode` that offers `command`: `current` when it does
    /// (a tool listed on several tabs stays where it was started), else the
    /// canonical command home when declared, else the first tab listing it (CAD-162).
    pub fn workbench_tab(
        &self,
        mode: Mode,
        command: Command,
        current: Option<usize>,
    ) -> Option<usize> {
        let command = visible_command(command);
        let tabs = &self.workspace(mode).tabs;
        let offers = |tab: &RibbonTab| {
            tab.tools
                .iter()
                .any(|id| self.tool(id).is_some_and(|tool| tool.action == command))
        };
        current
            .filter(|index| tabs.get(*index).is_some_and(offers))
            .or_else(|| {
                command_home(command)
                    .filter(|(home, _)| *home == mode)
                    .and_then(|(_, title)| {
                        tabs.iter()
                            .position(|tab| tab.title == title && offers(tab))
                    })
            })
            .or_else(|| tabs.iter().position(offers))
    }
    pub fn workspace(&self, mode: Mode) -> &Workspace {
        self.workspaces
            .iter()
            .find(|w| w.mode == mode)
            .expect("registered built-in workspace")
    }
    pub fn parse_line<'a>(&self, line: &'a str) -> Result<(Command, Vec<&'a str>), String> {
        let mut tokens = line.split_whitespace();
        let name = tokens.next().ok_or("Enter a command")?;
        let tool = self
            .resolve(name)
            .ok_or_else(|| format!("Unknown command '{name}'"))?;
        // A path consumes the entire tail, including consecutive spaces.
        if tool.action.file_destination()
            || matches!(
                tool.action,
                Command::Export(
                    crate::exchange::ExportTool::Run | crate::exchange::ExportTool::ScheduleCsv
                )
            )
        {
            let path = line.trim_start()[name.len()..].trim();
            return Ok((
                tool.action,
                (!path.is_empty()).then_some(path).into_iter().collect(),
            ));
        }
        Ok((tool.action, tokens.collect()))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    #[test]
    fn every_manual_example_resolves_to_an_executable_command() {
        let registry = Registry::default();
        let html = include_str!("../../../website/manual.html");
        let mut count = 0;
        for article in html
            .split("<article class=\"manual-entry\" id=\"feature-")
            .skip(1)
        {
            let id = article.split('"').next().unwrap();
            let entry = article.split("</article>").next().unwrap();
            let command = entry
                .split_once("class=\"command-example\"")
                .unwrap_or_else(|| panic!("{id} has no example"))
                .1
                .split_once("<code>")
                .unwrap()
                .1
                .split_once("</code>")
                .unwrap()
                .0;
            let (action, args) = registry
                .parse_line(command)
                .unwrap_or_else(|e| panic!("{id} {command} {e}"));
            let tool = registry
                .resolve(command.split_whitespace().next().unwrap())
                .unwrap();
            assert!(
                args.is_empty() || tool.accepts_values(),
                "{id} {command} does not accept values"
            );
            if let Some(expected) = registry.tool(id) {
                assert_eq!(action, expected.action, "{id} {command}");
            }
            count += 1;
        }
        let recipes: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../../tools/manual-recipes.json")).unwrap();
        assert_eq!(count, recipes.len());
    }
    #[test]
    fn drawing_weld_authoring_is_absent_and_model_weld_tools_stay_available() {
        let registry = Registry::default();
        assert!(registry.tool("drawing-weld").is_none());
        assert!(
            !registry
                .resolve("weld")
                .is_some_and(|tool| matches!(tool.action, Command::Drawing(_)))
        );
        assert!(
            registry
                .workspace(Mode::Drawings)
                .tabs
                .iter()
                .all(|tab| !tab.tools.contains(&"drawing-weld"))
        );
        assert!(registry.tool("weld-joint").is_some());
        assert!(registry.tool("weld-list").is_some());
    }

    #[test]
    fn assembly_and_library_compatibility_commands_are_not_specialist_ribbon_homes() {
        let registry = Registry::default();
        for tab in &registry.workspace(Mode::Model).tabs {
            for id in ["create-assembly", "place-component"] {
                assert!(
                    !tab.tools.contains(&id),
                    "{id} belongs to tree/global Library, not {}",
                    tab.title
                );
            }
        }
        assert!(
            !registry
                .workspace(Mode::Model)
                .tabs
                .iter()
                .find(|tab| tab.title == "Mechanical")
                .unwrap()
                .tools
                .contains(&"library")
        );
        assert_eq!(
            registry.tool("create-assembly").unwrap().action,
            Command::Assembly(crate::assembly::AssemblyTool::CreateAssembly)
        );
        assert_eq!(
            registry.tool("place-component").unwrap().action,
            Command::Assembly(crate::assembly::AssemblyTool::Place)
        );
        assert_eq!(
            registry.tool("library").unwrap().action,
            Command::Extension("library")
        );
        let motion = registry.workspace(Mode::Motion);
        assert_eq!(
            motion.tabs.iter().map(|tab| tab.title).collect::<Vec<_>>(),
            ["Motion", "Forces"]
        );
        assert_eq!(Mode::from_stored_name("Motion"), Some(Mode::Motion));
        assert_eq!(
            registry.resolve("simulation").unwrap().action,
            Command::Mode(Mode::Motion)
        );
        for tool in crate::assembly::AssemblyTool::ALL
            .into_iter()
            .filter(|tool| tool.motion_workspace())
        {
            assert!(motion.tabs.iter().any(|tab| tab.tools.contains(&tool.id())));
        }
    }
    #[test]
    fn motion_no_longer_registers_exploded_view() {
        let registry = Registry::default();
        for retired in ["explode", "exploded-view"] {
            assert!(registry.resolve(retired).is_none());
        }
        assert!(registry.search("exploded view").is_empty());
        assert!(registry.workspace(Mode::Motion).tabs.iter().all(|tab| {
            !tab.tools.contains(&"explode") && !tab.tools.contains(&"exploded-view")
        }));
    }

    #[test]
    fn associative_transfer_is_discoverable_in_model_relations() {
        let registry = Registry::default();
        let model = registry.workspace(Mode::Model);
        let common = model
            .tabs
            .iter()
            .position(|tab| tab.title == "Common")
            .unwrap();
        assert!(!model.tabs[common].tools.contains(&"transfer"));
        let relations = model
            .tabs
            .iter()
            .position(|tab| tab.title == "Relations")
            .unwrap();
        assert!(model.tabs[relations].tools.contains(&"transfer"));
        assert_eq!(
            registry.workbench_tab(Mode::Model, registry.tool("transfer").unwrap().action, None),
            Some(relations)
        );
    }
    #[test]
    fn project_mode_keeps_legacy_commands_while_search_and_labels_use_project() {
        let registry = Registry::default();
        for name in ["project-mode", "Parameters", "parameters", "params"] {
            let tool = registry
                .resolve(name)
                .expect("Project command or retained alias");
            assert_eq!(tool.action, Command::Mode(Mode::Parameters));
            assert_eq!(tool.label, "Project");
        }
        assert!(
            registry
                .search("project")
                .iter()
                .any(|tool| tool.label == "Project")
        );
        assert_eq!(
            registry.search("project")[0].action,
            Command::Mode(Mode::Parameters)
        );
        assert_eq!(registry.tool("Parameters").unwrap().label, "Project");
        assert_eq!(
            registry.resolve("project").unwrap().action,
            Command::External(crate::external_references::ExternalTool::Project),
            "the existing project-reference command remains compatible"
        );
    }
    #[test]
    fn mechanical_reuses_global_library_and_assembly_commands_without_new_modes() {
        let registry = Registry::default();
        assert_eq!(
            Mode::ALL.map(Mode::title),
            ["Project", "Model", "Simulation", "Drawings", "Render"]
        );
        let model = registry.workspace(Mode::Model);
        let mechanical = model
            .tabs
            .iter()
            .position(|tab| tab.title == "Mechanical")
            .unwrap();
        assert_eq!(
            model
                .tabs
                .iter()
                .find(|tab| tab.title == METAL_TITLE)
                .unwrap()
                .tools,
            [
                "sheet",
                "sheet-flange",
                "sheet-marks",
                "fastener",
                "tube",
                "cope",
                "weld-joint",
                "weld-list"
            ]
        );
        let found = registry.search("  MECHANICAL ");
        for id in &model.tabs[mechanical].tools {
            let tool = registry.tool(id).unwrap();
            assert!(found.iter().any(|found| found.id == *id));
            assert_eq!(
                registry.workbench_tab(Mode::Model, tool.action, Some(mechanical)),
                Some(mechanical)
            );
            if *id == "thread" {
                assert_eq!(tool.action, Command::Modeling(ModelingTool::Thread));
            } else if *id == "gear" {
                assert_eq!(tool.action, Command::Modeling(ModelingTool::Gear));
            } else if *id == "mechanical-part" {
                assert_eq!(tool.action, Command::Modeling(ModelingTool::MechanicalPart));
            } else if *id == "place-hardware" {
                assert_eq!(tool.action, Command::Extension("place-hardware"));
            } else if *id == "screw-connection" {
                assert_eq!(
                    tool.action,
                    Command::Modeling(ModelingTool::ScrewConnection)
                );
            } else if *id == "profile-connection" {
                assert_eq!(
                    tool.action,
                    Command::Modeling(ModelingTool::ProfileConnection)
                );
            } else if *id == "library" {
                assert_eq!(tool.action, Command::Extension("library"));
            } else {
                assert!(matches!(tool.action, Command::Assembly(_)));
            }
        }
        assert_eq!(
            registry
                .search("create screw")
                .iter()
                .map(|tool| tool.id)
                .collect::<Vec<_>>(),
            ["mechanical-part"]
        );
        for alias in ["wood-hardware", "screw-hardware"] {
            assert_eq!(
                registry.parse_line(alias).unwrap().0,
                Command::Modeling(ModelingTool::MechanicalPart),
            );
        }
        for alias in ["profile-member", "line-8-member", "aluminum-profile"] {
            let command = registry.parse_line(alias).unwrap().0;
            assert_eq!(command, Command::Modeling(ModelingTool::Member));
            assert_eq!(registry.location(command), Some((Mode::Model, METAL_TITLE)));
        }
    }
    #[test]
    fn finder_matches_labels_and_aliases_independently_of_case_and_surrounding_space() {
        let registry = Registry::default();
        assert_eq!(
            registry
                .search("  RECT ")
                .iter()
                .map(|t| t.action)
                .collect::<Vec<_>>(),
            DrawTool::RECTANGLE_MODES.map(Command::Draw).to_vec(),
            "the finder lists every rectangle mode, default first"
        );
        assert_eq!(
            registry
                .search("params")
                .iter()
                .map(|t| t.action)
                .collect::<Vec<_>>(),
            vec![Command::Mode(Mode::Parameters)]
        );
        assert_eq!(registry.search("  ").len(), registry.tools.len());
        assert!(registry.search("no-such-tool").is_empty());
    }
    #[test]
    fn command_line_aliases_reach_the_correct_tool_and_complete_without_guessing() {
        let registry = Registry::default();
        for alias in ["place-stl", "place-3mf", "place-obj"] {
            assert_eq!(
                registry.parse_line(alias).unwrap().0,
                Command::Extension("place-from-file")
            );
        }
        assert_eq!(registry.parse_line("window").unwrap().0, Command::NewWindow);
        assert_eq!(
            registry.parse_line("add-window").unwrap().0,
            Command::Modeling(ModelingTool::Window)
        );
        assert_eq!(registry.complete("place-3", |_| Some(0)), Some("place-3mf"));
        assert_eq!(registry.complete("pa", |_| Some(0)), None);
        assert_eq!(registry.complete("rect ", |_| Some(0)), None);
        assert_eq!(
            registry.complete("REC", |command| match command {
                Command::Draw(_) => Some(0),
                _ => Some(1),
            }),
            Some("rectangle")
        );
    }
    #[test]
    fn simulation_joint_motion_and_sketch_text_have_distinct_commands() {
        let registry = Registry::default();
        let simulation = Command::Mode(Mode::Motion);
        let motion = Command::Assembly(crate::assembly::AssemblyTool::Motion);
        let text = Command::Draw(DrawTool::Text);
        for (name, action) in [
            ("simulation", simulation),
            ("motion-mode", simulation),
            ("simulation-mode", simulation),
            ("Motion", motion),
            ("joint-value", motion),
            ("text", text),
        ] {
            assert_eq!(registry.parse_line(name).unwrap().0, action);
            let echo = registry.command_name(action).unwrap();
            assert_eq!(registry.parse_line(echo).unwrap().0, action);
        }
        assert_eq!(registry.complete("SIM", |_| Some(0)), Some("simulation"));
        assert_eq!(registry.complete("tex", |_| Some(0)), Some("text"));
        assert_eq!(registry.search("Simulation")[0].action, simulation);
        assert_eq!(registry.search("Text")[0].action, text);
        assert!(registry.search("Text / leader").is_empty());
        assert!(
            registry
                .search("leader")
                .iter()
                .any(|tool| tool.id == "drawing-leader")
        );
    }

    #[test]
    fn definitions_have_unique_ids_aliases_and_resolvable_ribbon_references() {
        let r = Registry::default();
        let mut ids = BTreeSet::new();
        let mut aliases = BTreeSet::new();
        for t in &r.tools {
            assert!(
                ids.insert(t.id.to_ascii_lowercase()),
                "Duplicate ID {}",
                t.id
            );
            for alias in t.aliases {
                assert!(
                    aliases.insert(alias.to_ascii_lowercase()),
                    "Duplicate alias {alias} on {}",
                    t.id
                );
            }
            // IDs and aliases share one namespace. A tool can alias its own ID.
            for name in std::iter::once(t.id).chain(t.aliases.iter().copied()) {
                let owner = r.resolve(&name.to_ascii_uppercase()).unwrap();
                assert_eq!(owner.id, t.id, "Conflicting command name {name}");
            }
        }
        for w in &r.workspaces {
            for tab in &w.tabs {
                for id in &tab.tools {
                    assert!(r.tool(id).is_some());
                }
            }
        }
        assert_eq!(
            r.parse_line("rect 0 0 80 60").unwrap(),
            (
                Command::Draw(DrawTool::Rectangle),
                vec!["0", "0", "80", "60"]
            )
        );
        assert!(r.parse_line("rm -rf /").is_err());
        assert_eq!(
            r.location(Command::Extension("render-view")),
            Some((Mode::Parameters, "General"))
        );
        assert_eq!(
            r.location(Command::Mode(Mode::Export)),
            Some((Mode::Parameters, "Export"))
        );
    }
    #[test]
    fn drawing_catalog_drives_command_aliases_and_all_common_ribbon_buttons() {
        let registry = Registry::default();
        let common = &registry.workspace(Mode::Sketch).tabs[0];
        for draw in DrawTool::ALL {
            let tool = registry.tool(draw.id()).unwrap();
            assert_eq!(tool.action, Command::Draw(draw));
            assert_eq!(tool.label, draw.label());
            assert!(common.tools.contains(&draw.id()));
            for alias in draw.aliases() {
                assert_eq!(registry.parse_line(alias).unwrap().0, Command::Draw(draw));
            }
        }
        assert!(common.tools.contains(&"construction"));
        assert_eq!(
            registry.resolve("construction").unwrap().action,
            Command::Construction
        );
        assert_eq!(
            registry.parse_line("rect 0 0 1 1").unwrap().0,
            Command::Draw(DrawTool::Rectangle)
        );
    }
    #[test]
    fn drawing_page_tools_share_the_catalog_across_ribbon_and_command_entry() {
        let registry = Registry::default();
        for tool in crate::drawings::DrawingTool::ALL {
            let registered = registry.tool(tool.id()).unwrap();
            assert_eq!(registered.action, Command::Drawing(tool));
            assert_eq!(registered.label, tool.label());
            assert!(
                registry
                    .workspace(Mode::Drawings)
                    .tabs
                    .iter()
                    .any(|tab| tab.tools.contains(&tool.id()))
            );
            for alias in tool.aliases() {
                assert_eq!(
                    registry.parse_line(alias).unwrap().0,
                    Command::Drawing(tool)
                );
            }
        }
        assert_eq!(
            registry.parse_line("projection").unwrap().0,
            Command::Drawing(crate::drawings::DrawingTool::Projection)
        );
    }

    #[test]
    fn drawing_common_keeps_model_view_search_and_annotation_workbench_routes() {
        use crate::drawings::DrawingTool;

        let registry = Registry::default();
        let add_view = Command::Drawing(DrawingTool::AddView);
        assert_eq!(registry.parse_line("addview").unwrap().0, add_view);
        for query in ["Add model view", "Add view"] {
            assert!(
                registry
                    .search(query)
                    .iter()
                    .any(|tool| tool.action == add_view)
            );
        }

        for tool in [
            DrawingTool::Text,
            DrawingTool::Dimension,
            DrawingTool::DraftDimension,
            DrawingTool::Leader,
            DrawingTool::Table,
            DrawingTool::ScheduleTable,
        ] {
            let command = Command::Drawing(tool);
            assert!(
                registry
                    .search(tool.label())
                    .iter()
                    .any(|entry| entry.action == command)
            );
            assert_eq!(registry.location(command), Some((Mode::Drawings, "Common")));
            assert_eq!(
                registry.workbench_tab(Mode::Drawings, command, Some(0)),
                Some(0)
            );
            assert_eq!(
                registry.workbench_tab(Mode::Drawings, command, Some(1)),
                Some(0)
            );
            assert_eq!(
                registry.workbench_tab(Mode::Drawings, command, None),
                Some(0)
            );
        }
        assert_eq!(
            registry.location(Command::Drawing(DrawingTool::DraftLine)),
            Some((Mode::Drawings, "Drafting"))
        );
    }

    #[test]
    fn external_reference_tools_share_active_sketch_ribbon_and_command_catalog() {
        let registry = Registry::default();
        let tab = registry
            .workspace(Mode::Sketch)
            .tabs
            .iter()
            .find(|tab| tab.title == "References")
            .unwrap();
        assert!(tab.requires_active_sketch);
        for tool in crate::external_references::ExternalTool::ALL {
            assert_eq!(
                registry.tool(tool.id()).unwrap().action,
                Command::External(tool)
            );
            assert!(tab.tools.contains(&tool.id()));
            for alias in tool.aliases() {
                assert_eq!(
                    registry.parse_line(alias).unwrap().0,
                    Command::External(tool)
                );
            }
        }
        for action in ["preview", "apply", "discard"] {
            assert!(tab.tools.contains(&action));
        }
    }
    #[test]
    fn sketch_operation_catalog_drives_edit_ribbon_and_unambiguous_aliases() {
        let registry = Registry::default();
        let edit = registry
            .workspace(Mode::Sketch)
            .tabs
            .iter()
            .find(|tab| tab.title == "Edit")
            .unwrap();
        assert!(edit.requires_active_sketch);
        assert_eq!(
            edit.tools,
            OperationTool::ALL
                .into_iter()
                .map(OperationTool::id)
                .collect::<Vec<_>>()
        );
        for operation in OperationTool::ALL {
            let tool = registry.tool(operation.id()).unwrap();
            assert_eq!(tool.action, Command::SketchOperation(operation));
            assert_eq!(tool.label, operation.label());
            for alias in operation.aliases() {
                assert_eq!(
                    registry.resolve(alias).unwrap().action,
                    Command::SketchOperation(operation)
                );
            }
        }
        assert_eq!(
            registry.resolve("move").unwrap().action,
            Command::Modeling(ModelingTool::Move)
        );
    }
    #[test]
    fn modeling_ribbon_and_aliases_use_the_shared_tool_catalog() {
        let registry = Registry::default();
        assert!(registry.tool("frame").is_none());
        for tool in ModelingTool::ALL {
            if tool == ModelingTool::Frame {
                continue;
            }
            let registered = registry.tool(tool.id()).unwrap();
            assert_eq!(registered.action, Command::Modeling(tool));
            assert_eq!(registered.label, tool.label());
            assert_eq!(
                registry.workspace(Mode::Model).tabs[0]
                    .tools
                    .contains(&tool.id()),
                !tool.is_architecture()
                    && !matches!(
                        tool,
                        ModelingTool::Copy
                            | ModelingTool::Thread
                            | ModelingTool::Gear
                            | ModelingTool::MechanicalPart
                            | ModelingTool::ScrewConnection
                            | ModelingTool::ProfileConnection
                            | ModelingTool::Boolean
                            | ModelingTool::Panel
                            | ModelingTool::Cabinet
                            | ModelingTool::WoodBox
                            | ModelingTool::Paneling
                            | ModelingTool::AttachedPaneling
                            | ModelingTool::Joint
                            | ModelingTool::Machining
                            | ModelingTool::ShelfPins
                            | ModelingTool::LooseTenon
                            | ModelingTool::FdmBridge
                            | ModelingTool::FdmSupport
                            | ModelingTool::SurfaceStructure
                            | ModelingTool::Member
                            | ModelingTool::Frame
                            | ModelingTool::Connection
                            | ModelingTool::Weld
                            | ModelingTool::WeldSchedule
                            | ModelingTool::Sheet
                    ),
                "Copy shares the Move / Copy ribbon entry; Boolean is offered as Join / Subtract / Intersect; workbench tools live on their Architecture, Wood, Metal and Other tabs"
            );
            if matches!(
                tool,
                ModelingTool::Member
                    | ModelingTool::Connection
                    | ModelingTool::Weld
                    | ModelingTool::WeldSchedule
            ) {
                let metal = registry
                    .workspace(Mode::Model)
                    .tabs
                    .iter()
                    .find(|t| t.title == METAL_TITLE);
                assert!(metal.unwrap().tools.contains(&tool.id()));
            }
            if tool.is_architecture() {
                let architecture = registry
                    .workspace(Mode::Model)
                    .tabs
                    .iter()
                    .find(|t| t.title == "Architecture");
                assert!(architecture.unwrap().tools.contains(&tool.id()));
            }
            if tool == ModelingTool::Sheet {
                let tab = registry
                    .workspace(Mode::Model)
                    .tabs
                    .iter()
                    .find(|t| t.title == METAL_TITLE);
                assert!(tab.unwrap().tools.contains(&tool.id()));
            }
            if tool.fdm_kind().is_some() {
                let fdm = registry
                    .workspace(Mode::Model)
                    .tabs
                    .iter()
                    .find(|t| t.title == "Other");
                assert!(fdm.unwrap().tools.contains(&tool.id()));
                assert_eq!(registry.resolve(tool.aliases()[0]).unwrap().id, tool.id());
            }
            if matches!(
                tool,
                ModelingTool::Panel
                    | ModelingTool::Cabinet
                    | ModelingTool::WoodBox
                    | ModelingTool::Paneling
                    | ModelingTool::AttachedPaneling
                    | ModelingTool::Joint
                    | ModelingTool::Machining
                    | ModelingTool::ShelfPins
                    | ModelingTool::LooseTenon
            ) {
                let wood = registry
                    .workspace(Mode::Model)
                    .tabs
                    .iter()
                    .find(|t| t.title == "Wood");
                assert!(wood.unwrap().tools.contains(&tool.id()));
            }
            for alias in tool.aliases() {
                assert_eq!(
                    registry.resolve(alias).unwrap().action,
                    Command::Modeling(tool)
                );
            }
        }
    }
}

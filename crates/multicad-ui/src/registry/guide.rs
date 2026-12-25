//! Shared by command help and the developer coverage report.
use super::{Command, ModelingTool, Tool};
use crate::exchange::ExportTool;

impl Command {
    pub(crate) fn file_destination(self) -> bool {
        matches!(
            self,
            Self::Open
                | Self::SaveAs
                | Self::ImportSource
                | Self::ImportArtwork
                | Self::ExportViewportPng
                | Self::Print(crate::print::PrintTool::Write)
                | Self::Extension("export-all" | "project-image")
                | Self::Extension(
                    "place-from-file"
                        | "place-project"
                        | "include-file"
                        | "import-step"
                        | "import-kicad"
                        | "import-update"
                )
        )
    }
}

impl Tool {
    /// Distinguish an operation accepting values from an interactive launcher.
    pub fn syntax(&self) -> String {
        match self.action {
            action if action.file_destination() => format!("{} [ABSOLUTE_PATH]", self.id),
            Command::Draw(tool) => tool.usage().into(),
            Command::Modeling(tool) if matches!(tool,ModelingTool::Box|ModelingTool::Cylinder|ModelingTool::Sphere) => tool.usage().trim_start_matches("Usage: ").into(),
            Command::SketchOperation(tool) => tool.usage(),
            Command::Assembly(_) | Command::Modeling(_) | Command::WoodPreset(_) | Command::EquipmentPreset(_) | Command::PlantPreset(_) | Command::BooleanOperation(_) => format!("{} · controls [FIELD] · set FIELD = VALUE · choose MENU = OPTION · press LABEL",self.id),
            Command::Parameter => "param NAME UNIT VALUE_OR_EXPRESSION".into(),
            Command::NewSketch => "new-sketch [xy|xz|yz [OFFSET_MM [ROTATION_DEG]]]".into(),
            Command::Dimension => "dim [VALUE [UNIT]]".into(),
            Command::Export(ExportTool::Run) => format!("{} [ABSOLUTE_DIRECTORY]", self.id),
            Command::Export(ExportTool::ScheduleCsv) => format!("{} [ABSOLUTE_CSV_PATH]", self.id),
            Command::Extension("help") => "help COMMAND".into(),
            Command::Extension("commands") => "commands [FILTER]".into(),
            Command::Extension("list") => "list projects|snaps|sketches|parts|instances|features|planes|groups|all|entities|constraints|faces|edges|vertices [OWNER]".into(),
            Command::Extension("use-project") => "use-project NAME_OR_ID".into(),
            Command::Extension("open-sketch") => "open-sketch NAME_OR_ID".into(),
            Command::Extension("pick") => "pick part|instance|sketch|curve|point|constraint NAME_OR_ID [, MORE] or face|edge|vertex OWNER ORDINAL[,ORDINAL] or face OWNER ORDINAL at U V or flange N [flip] or snap N or mixed point:1,point:2,curve:3".into(),
            Command::Extension("edit-feature") => "edit-feature NAME_OR_ID".into(),
            Command::Extension("constrain") => "constrain TYPE [VALUE [UNIT]] | value NUMBER [UNIT] | remove".into(),
            Command::Extension("set") => "set FIELD = VALUE".into(),
            Command::Extension("press") => "press LABEL_OR_#ID".into(),
            Command::Extension("controls") => "controls [FILTER]".into(),
            Command::Extension("choose") => "choose MENU = OPTION".into(),
            Command::Extension("camera") => "camera front|back|left|right|top|bottom|home|fit|orbit YAW PITCH|pan DX DY|zoom FACTOR".into(),
            Command::Extension("paper") => "paper X Y [NOTE TEXT] | references | ref N | finish | cancel".into(),
            Command::Extension("path") => "path X1 Y1 X2 Y2 ... [closed]".into(),
            Command::Extension("at") => "at X Y | wall SEGMENT OFFSET_MM".into(),
            Command::Extension("cutaway") => "cutaway new|edit X Y Z NX NY NZ NAME | use NAME | only NAME[,NAME] | all | reverse | off".into(),
            _ => self.id.into(),
        }
    }

    pub fn selection_help(&self) -> &'static str {
        match self.action {
            Command::Modeling(tool) => tool.requirements(),
            Command::WoodPreset(preset) => preset.tool().requirements(),
            Command::BooleanOperation(_) => ModelingTool::Boolean.requirements(),
            Command::Draw(_) => "Open an editable sketch.",
            Command::SketchOperation(_) => {
                "Open a sketch and pick points or curves. For Trim and Extend pick the target first and the boundaries next. Preview, apply or discard."
            }
            Command::EquipmentPreset(_) | Command::PlantPreset(_) => {
                "Use at X Y or at wall SEGMENT OFFSET_MM. Apply or discard."
            }
            Command::Extension("constrain") => {
                "Pick points or curves in order. Fix, coincident, horizontal, vertical, parallel, perpendicular, tangent, equal, symmetry, distance, length, radius, diameter or angle. Use mm or deg by default. Preview, apply or discard."
            }
            Command::Extension("include-file") => {
                "Copy an existing project into an editable group. Changes stay in this document."
            }
            Command::Extension("cutaway") => {
                "Model in 3D. New and edit save a plane immediately. Use list planes and list all. Only takes comma-separated part, group, instance or assembly names or IDs. Reverse and off affect the display only."
            }
            Command::Dimension => "Select a curve in the active sketch.",
            _ => "",
        }
    }

    pub fn accepts_values(&self) -> bool {
        match self.action {
            action if action.file_destination() => true,
            Command::Draw(_) => true,
            Command::Modeling(
                ModelingTool::Box | ModelingTool::Cylinder | ModelingTool::Sphere,
            )
            | Command::SketchOperation(_)
            | Command::Parameter
            | Command::NewSketch
            | Command::Dimension
            | Command::Export(ExportTool::Run | ExportTool::ScheduleCsv)
            | Command::Extension(
                "help" | "list" | "cutaway" | "at" | "camera" | "paper" | "path" | "choose" | "set"
                | "press" | "controls" | "use-project" | "open-sketch" | "pick" | "edit-feature"
                | "constrain" | "commands",
            ) => true,
            _ => false,
        }
    }
}

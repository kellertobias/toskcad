//! Shared by command help and the developer coverage report.
use super::{Command, DrawTool, ModelingTool, Tool};
use crate::exchange::ExportTool;

impl Tool {
    /// Distinguish an operation accepting values from an interactive launcher.
    pub fn syntax(&self) -> String {
        match self.action {
            Command::Draw(tool) => tool.usage().into(),
            Command::Modeling(tool) => tool.usage().trim_start_matches("Usage: ").into(),
            Command::SketchOperation(tool) => tool.usage(),
            Command::Assembly(tool) => tool.usage().into(),
            Command::Parameter => "param NAME UNIT VALUE_OR_EXPRESSION".into(),
            Command::NewSketch => "new-sketch [xy|xz|yz]".into(),
            Command::Dimension => "dim [VALUE [UNIT]]".into(),
            Command::Export(ExportTool::Run) => format!("{} [ABSOLUTE_DIRECTORY]", self.id),
            Command::Export(ExportTool::ScheduleCsv) => format!("{} [ABSOLUTE_CSV_PATH]", self.id),
            Command::Extension("help") => "help COMMAND".into(),
            Command::Extension("commands") => "commands [FILTER]".into(),
            _ => self.id.into(),
        }
    }

    pub fn selection_help(&self) -> &'static str {
        match self.action {
            Command::Modeling(tool) => tool.requirements(),
            Command::WoodPreset(preset) => preset.tool().requirements(),
            Command::BooleanOperation(_) => ModelingTool::Boolean.requirements(),
            Command::Draw(_) | Command::SketchOperation(_) => "Open an editable sketch.",
            Command::Dimension => "Select a curve in the active sketch.",
            _ => "",
        }
    }

    pub fn accepts_values(&self) -> bool {
        match self.action {
            Command::Draw(tool) => {
                !matches!(tool, DrawTool::Fillet | DrawTool::Chamfer | DrawTool::Text)
            }
            Command::Modeling(
                ModelingTool::Box | ModelingTool::Cylinder | ModelingTool::Sphere,
            )
            | Command::Parameter
            | Command::NewSketch
            | Command::Dimension
            | Command::Export(ExportTool::Run | ExportTool::ScheduleCsv)
            | Command::Extension("help" | "commands") => true,
            _ => false,
        }
    }
}

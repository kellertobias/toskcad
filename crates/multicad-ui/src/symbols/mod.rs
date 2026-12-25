//! Reusable, pinned source definitions with native-checked transactional edits.
pub(crate) mod architecture;
mod controller;
mod fields;
mod forms;
mod hardware_details;
mod inspector;
mod installed;
mod plan_preview;
mod proof;
#[cfg(test)]
mod representation_tests;
#[cfg(test)]
mod tests;
pub use architecture::Command as ArchitecturalSymbolCommand;
pub use controller::SymbolController;
pub(crate) use fields::Overrides as SymbolOverrides;
use multicad_core::document::EntityId;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolTool {
    Create,
    Library,
    HardwareLibrary,
    Place,
    Edit,
    Update,
}
impl SymbolTool {
    pub fn label(self) -> &'static str {
        match self {
            Self::Create => "Create symbol",
            Self::Library | Self::HardwareLibrary => "Library",
            Self::Place => "Place symbol",
            Self::Edit => "Edit symbol instance",
            Self::Update => "Update symbol definition",
        }
    }
    pub(crate) fn is_library(self) -> bool {
        matches!(self, Self::Library | Self::HardwareLibrary)
    }
}
#[derive(Clone, Debug, Default)]
pub struct SymbolSelection {
    pub component: Option<EntityId>,
    pub instance: Option<EntityId>,
    pub plan_sketch: Option<EntityId>,
    pub parent: Option<EntityId>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SymbolAction {
    DrawConstruction {
        definition: EntityId,
        role: multicad_core::symbols::architecture::ArchitectureRole,
    },
    ImportLibrary,
    PlaceProject,
    IncludeFile,
    RetryLibraryCatalogue,
    OpenInstalled(std::path::PathBuf),
    OpenInstalledForPlace(std::path::PathBuf),
    SaveDefinition(EntityId),
    EditSharedGeometry(EntityId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LibraryIntent {
    browser: u64,
    results: u64,
}

impl LibraryIntent {
    pub(crate) fn matches(self, current: Self, placing: bool) -> bool {
        self.browser == current.browser && (!placing || self.results == current.results)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SymbolOutcome {
    Applied {
        selected: Vec<EntityId>,
        label: &'static str,
    },
    Cancelled,
}

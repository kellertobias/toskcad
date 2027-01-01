//! Native application composition over canonical sessions and declarative tools.
pub use crate::storage::DocumentStorage;
mod architecture;
#[cfg(test)]
#[path = "application/architecture_tests.rs"]
mod architecture_tests;
mod closing;
mod closing_backdrop;
pub(crate) mod context_help;
#[cfg(test)]
mod context_help_tests;
mod control_commands;
#[cfg(test)]
#[path = "application/curved_cutout_tests.rs"]
mod curved_cutout_tests;
#[cfg(test)]
#[path = "application/curved_wall_tests.rs"]
mod curved_wall_tests;
mod document_open;
mod drawing_pdf;
mod duplicate;
mod dxf_preview;
mod examples_gallery;
mod export_folder;
mod export_workspace;
pub mod external_control;
#[cfg(test)]
#[path = "external_reference_app_tests.rs"]
mod external_reference_tests;
#[cfg(test)]
#[path = "application/fdm_retirement_tests.rs"]
mod fdm_retirement_tests;
mod files;
#[cfg(test)]
mod generator_tests;
mod global_actions;
mod ground;
mod include_file;
mod library;
mod mechanical_imports;
mod mesh_files;
mod model_clipboard;
#[cfg(test)]
#[path = "application/modeled_fence_tests.rs"]
mod modeled_fence_tests;
#[cfg(test)]
#[path = "application/motion_tool_retirement_tests.rs"]
mod motion_tool_retirement_tests;
mod native_picker;
mod panel_cut_list;
mod parameter_leave;
#[cfg(test)]
#[path = "application/pedestal_tests.rs"]
mod pedestal_tests;
mod print;
mod print_plate;
mod project;
mod project_reference;
mod render;
mod save_preview;
mod schedule_files;
mod screw_connections;
mod selectors;
mod settings;
mod shared_symbol_geometry;
mod sheet_metal;
mod simulation;
mod spatial_commands;
#[cfg(test)]
#[path = "application/stairwell_tests.rs"]
mod stairwell_tests;
mod startup_update;
mod studio;
pub use studio::{render_scene_png, validate_render_size};
mod symbol_files;
mod viewport_png;
mod welcome;
#[cfg(test)]
use crate::sketch_editor::DrawTool;
use crate::storage::{FileStamp, FileWorker};
use crate::{
    controls::{self, TabColors},
    icons::{self, Icon},
    parameter_editor::ParameterEditor,
    registry::{Command, Mode, Registry},
    shortcuts::{self, Action as ShortcutAction, ShortcutMap},
    sketch_editor::SketchEditor,
};
use eframe::egui::{self, Color32};
use files::{PendingFile, Replacement};
use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    document::{Document, Entity, EntityData, EntityId, Mutation},
    project_file::{ProjectFile, ProjectResources},
};
pub use startup_update::{StartupUpdate, StartupUpdateDecision, StartupUpdateEvent};
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
};
pub struct Project {
    scripts_view: bool,
    selected_script: Option<EntityId>,
    model_guide_dismissed: bool,
    model_guide_remember_dismissal: bool,
    architecture_category: Option<crate::architecture_navigation::Category>,
    equipment_catalog: Option<architecture::EquipmentCatalog>,
    planting_catalog: bool,
    ground_editor: Option<ground::Editor>,
    studio: studio::Studio,
    view: crate::recent_projects::RecentView,
    view_restore_pending: bool,
    view_needs_record: bool,
    local_id: EntityId,
    pub resources: ProjectResources,
    pub file_stamp: Option<FileStamp>,
    pub imported_from: Option<PathBuf>,
    recovery_revision: Option<u64>,
    observed_revision: u64,
    recovery_due: Option<f64>,
    pub session: Session,
    pub editor: ParameterEditor,
    pub sketch: SketchEditor,
    pub drawings: crate::drawings::DrawingEditor,
    pub exchange: crate::exchange::ExportWorkspace,
    pub print: crate::print::PrintWorkspace,
    simulation: simulation::Workspace,
    plate: crate::print::PlateEditor,
    plate_jobs: crate::print::PlateJobs,
    plate_active: bool,
    sheet_pattern: crate::sheet_pattern::Workspace,
    measure_return_view: Option<(Mode, usize)>,
    pub path: Option<PathBuf>,
    pub scene: crate::viewport::SceneFeed,
    /// External control audit and the changes awaiting review.
    pub control: multicad_core::control::ControlLedger,
    /// The status line this project last showed, or a receipt from one of
    /// its background jobs that finished while another tab was active.
    status: Option<(String, bool)>,
    shared_geometry: Option<shared_symbol_geometry::SharedGeometryEdit>,
}
impl Project {
    pub fn new(document: Document) -> Result<Self, String> {
        let session = Session::new(document).map_err(|e| e.to_string())?;
        let editor = ParameterEditor::new(&session);
        Ok(Self {
            model_guide_dismissed: false,
            model_guide_remember_dismissal: false,
            architecture_category: None,
            equipment_catalog: None,
            planting_catalog: false,
            ground_editor: None,
            studio: Default::default(),
            view: Default::default(),
            view_restore_pending: false,
            view_needs_record: false,
            local_id: EntityId::new(),
            resources: ProjectResources::default(),
            file_stamp: None,
            imported_from: None,
            recovery_revision: None,
            observed_revision: 0,
            recovery_due: None,
            session,
            editor,
            scripts_view: false,
            selected_script: None,
            sketch: SketchEditor::default(),
            drawings: Default::default(),
            exchange: Default::default(),
            print: Default::default(),
            simulation: Default::default(),
            plate: Default::default(),
            plate_jobs: Default::default(),
            plate_active: false,
            sheet_pattern: Default::default(),
            measure_return_view: None,
            path: None,
            scene: Default::default(),
            control: Default::default(),
            status: None,
            shared_geometry: None,
        })
    }
    fn snapshot(&self) -> Result<ProjectFile, String> {
        ProjectFile::with_resources(self.session.document().clone(), self.resources.clone())
    }
    fn dirty(&self) -> bool {
        self.session.dirty() || self.pending_edits()
    }
    fn pending_edits(&self) -> bool {
        self.editor.info_dirty() || self.pending_non_metadata_edits()
    }
    fn pending_non_metadata_edits(&self) -> bool {
        self.editor.rows_dirty()
            || self.studio.pending()
            || self.ground_editor.is_some()
            || self.sketch.has_pending_edits()
            || self.drawings.dirty()
            || self.exchange.dirty()
            || self.plate.dirty()
    }
    fn display_name(&self) -> std::borrow::Cow<'_, str> {
        let name = self.session.document().name();
        if self.shared_geometry.is_some() {
            crate::localization::localized_format!(
                "{name} · shared geometry",
                "{name} · gemeinsame Geometrie"
            )
            .into()
        } else {
            name.into()
        }
    }
    fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.display_name().into_owned())
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum FileAction {
    ScriptEditor,
    ImportPreferences,
    ExportPreferences,
    Save,
    Open,
    Import,
    SymbolOpen,
    SymbolSave(EntityId),
    Artwork,
    PlaceMesh,
    ReferenceImage,
    PlaceProject(Channel),
    IncludeFile(Channel),
    PreviewImage,
    SurfaceHeightMap(crate::modeling::FormStamp),
    Mechanical(crate::mechanical_import::SourceKind, Option<EntityId>),
    PrintPackage,
    PrintPlate(EntityId),
    ScheduleCsv,
    SheetDxf(EntityId, u64, usize),
    ViewportPng,
    ExportFolder,
    ExportArchive,
}
struct CommandRecord {
    input: String,
    result: String,
    error: bool,
    channel: Channel,
}
pub struct Application {
    pub projects: Vec<Project>,
    welcome: bool,
    welcome_logo: Option<egui::TextureHandle>,
    welcome_placeholder: Option<EntityId>,
    recent_worker: Option<crate::recent_projects::RecentWorker>,
    recents: Vec<crate::recent_projects::RecentProject>,
    recent_error: Option<String>,
    library: library::LibraryState,
    examples: examples_gallery::ExamplesState,
    pub active: usize,
    pub mode: Mode,
    pub registry: Registry,
    tab: usize,
    /// Specialized tool last started per project, highlighted while its
    /// form or page draft is open.
    active_tool: Option<(usize, Command)>,
    /// The last Model tool started and the repeatable settings it last had;
    /// a plain right-click in the Model viewport restarts it (CAD-413).
    last_model_tool: Option<(usize, Command)>,
    last_model_settings: Option<crate::modeling::ToolSettings>,
    storage: FileWorker,
    pending_files: BTreeMap<u64, PendingFile>,
    replacement: Option<Replacement>,
    recoveries: crate::storage::RecoveryListing,
    recovery_open: bool,
    render_preview: Option<render::Preview>,
    message: String,
    command: String,
    command_log: VecDeque<CommandRecord>,
    command_history_open: bool,
    control_command: Option<control_commands::Pending>,
    message_error: bool,
    file_action: Option<FileAction>,
    file_path: String,
    file_document: Option<multicad_core::document::EntityId>,
    file_picker: Option<Box<dyn crate::file_picker::FilePicker>>,
    viewport_png: viewport_png::State,
    picker_scope: Option<native_picker::PickerScope>,
    include_draft: Option<include_file::Draft>,
    picker_started: bool,
    picker_generation: u64,
    document_opens: std::collections::VecDeque<PathBuf>,
    dxf_preview: Option<dxf_preview::Viewer>,
    find_open: bool,
    find: String,
    find_index: usize,
    history_open: bool,
    import_open: bool,
    close_confirm: bool,
    close_project_confirm: Option<EntityId>,
    parameter_leave: Option<parameter_leave::ParameterLeave>,
    close_allowed: bool,
    close_after_recents: bool,
    close_save: Option<closing::CloseSave>,
    close_backdrop: closing_backdrop::Backdrop,
    startup_update: startup_update::State,
    pub shortcuts: ShortcutMap,
    shortcut_runtime: shortcuts::Runtime,
    shortcut_help: bool,
    focus_search: bool,
    focus_command: bool,
    dialog_command: Option<(egui::LayerId, String)>,
    text_input_was_focused: bool,
    model_clipboard: Option<model_clipboard::ModelClipboard>,
    scene_backends: Option<crate::viewport::BackendFactory>,
    script_root: Option<PathBuf>,
    model_backends: Option<crate::viewport::BackendFactory>,
    external_queries: Option<crate::external_references::ExternalQueryBackendFactory>,
    drawing_backends: Option<crate::drawings::DrawingBackendFactory>,
    measurement_backends: Option<crate::inspection::MeasurementBackendFactory>,
    assembly_queries: Option<crate::assembly::AssemblyInspectionBackendFactory>,
    export_backends: Option<crate::exchange::BackendFactory>,
    print_backends: Option<crate::print::PrintBackendFactory>,
    sheet_pattern_backends: Option<crate::sheet_pattern::BackendFactory>,
    sketch_queries: Option<crate::sketch_evaluation::RegionQueryFactory>,
    repair_set_checker: Option<crate::reference_repair_set::RepairSetChecker>,
    external_control: Option<Box<dyn external_control::ExternalControl>>,
    control_bindings: BTreeMap<u64, EntityId>,
    /// Client actor IDs whose changes apply without review in this window.
    trusted_clients: std::collections::BTreeSet<String>,
    review_preview: Option<external_control::ReviewPreview>,
    mechanical_imports: Option<crate::mechanical_import::MechanicalImportBackendRef>,
    /// User-local Settings (CAD-187); never part of a project.
    preferences: crate::preferences::Preferences,
    system_language: crate::localization::Language,
    preference_worker: Option<crate::preferences::PreferenceWorker>,
    preference_error: Option<String>,
    preference_transfer: Option<Result<&'static str, String>>,
    applied_ui_scale: u8,
    settings_open: bool,
    settings_centering: bool,
    library_management_open: bool,
}
impl Application {
    pub fn new(storage: Box<dyn DocumentStorage>) -> Result<Self, String> {
        let mut app = Self {
            projects: vec![Project::new(
                Document::new("Untitled").map_err(|e| e.to_string())?,
            )?],
            welcome: false,
            welcome_logo: None,
            welcome_placeholder: None,
            recent_worker: None,
            recents: vec![],
            recent_error: None,
            library: Default::default(),
            examples: Default::default(),
            active: 0,
            mode: Mode::Parameters,
            registry: Registry::default(),
            tab: 0,
            active_tool: None,
            last_model_tool: None,
            last_model_settings: None,
            storage: FileWorker::new(storage)?,
            pending_files: BTreeMap::new(),
            replacement: None,
            recoveries: Default::default(),
            recovery_open: false,
            render_preview: None,
            message: "New project. Add project details or open Parameters.".into(),
            command: String::new(),
            command_log: VecDeque::new(),
            command_history_open: false,
            control_command: None,
            message_error: false,
            file_action: None,
            file_path: String::new(),
            file_document: None,
            file_picker: None,
            viewport_png: Default::default(),
            picker_scope: None,
            include_draft: None,
            picker_started: false,
            picker_generation: 0,
            document_opens: Default::default(),
            dxf_preview: None,
            find_open: false,
            find: String::new(),
            find_index: 0,
            history_open: false,
            import_open: false,
            close_confirm: false,
            close_project_confirm: None,
            parameter_leave: None,
            close_allowed: false,
            close_after_recents: false,
            close_save: None,
            close_backdrop: Default::default(),
            startup_update: Default::default(),
            shortcuts: ShortcutMap::standard(),
            shortcut_runtime: shortcuts::Runtime::default(),
            shortcut_help: false,
            focus_search: false,
            focus_command: false,
            dialog_command: None,
            text_input_was_focused: false,
            model_clipboard: None,
            scene_backends: None,
            script_root: None,
            model_backends: None,
            external_queries: None,
            drawing_backends: None,
            measurement_backends: None,
            assembly_queries: None,
            export_backends: None,
            print_backends: None,
            sheet_pattern_backends: None,
            external_control: None,
            control_bindings: BTreeMap::new(),
            trusted_clients: Default::default(),
            review_preview: None,
            mechanical_imports: None,
            sketch_queries: None,
            repair_set_checker: None,
            preferences: crate::preferences::Preferences::defaults(&Registry::default()),
            system_language: crate::localization::Language::English,
            preference_worker: None,
            preference_error: None,
            preference_transfer: None,
            applied_ui_scale: 100,
            settings_open: false,
            settings_centering: false,
            library_management_open: false,
        };
        crate::preferences::set_length_unit(app.preferences.length_unit);
        crate::preferences::set_scale_step_percent(app.preferences.scale_step_percent);
        app.discover_recoveries()?;
        Ok(app)
    }
    fn should_defer_close(&self) -> bool {
        self.close_save.is_some()
            || self.capture_pending()
            || self
                .projects
                .iter()
                .filter(|p| Some(p.local_id) != self.welcome_placeholder)
                .any(|p| {
                    p.dirty() || p.exchange.writing() || p.print.writing() || p.plate_jobs.writing()
                })
            || self
                .pending_files
                .values()
                .any(|job| !matches!(job, PendingFile::Discover))
            || self.picker_scope.is_some()
    }
    pub fn current(&self) -> &Project {
        &self.projects[self.active]
    }
    pub fn with_document(
        storage: Box<dyn DocumentStorage>,
        document: Document,
    ) -> Result<Self, String> {
        let mut app = Self::new(storage)?;
        app.projects[0] = Project::new(document)?;
        app.message = "Source snapshot imported · Save As creates a native project".into();
        Ok(app)
    }
    pub fn set_scene_backends(&mut self, factory: crate::viewport::BackendFactory) {
        for project in &mut self.projects {
            project.scene.set_backend(factory());
        }
        self.scene_backends = Some(factory);
    }
    /// Separate workers evaluate uncommitted candidates. Canonical scene
    /// publication never receives a prepared modeling document.
    pub fn set_model_backends(&mut self, factory: crate::viewport::BackendFactory) {
        for project in &mut self.projects {
            project.sketch.set_model_backend(factory());
            project.sketch.material_library_mut().set_backend(factory());
            project.sketch.set_assembly_backend(factory());
            project.sketch.set_transfer_backend(factory());
            project.sketch.set_external_backend(factory());
            project.sketch.set_symbol_backend(factory());
        }
        self.model_backends = Some(factory);
    }
    pub fn set_export_backends(
        &mut self,
        factory: crate::exchange::BackendFactory,
    ) -> Result<(), String> {
        if self.projects.iter().any(|p| p.exchange.pending()) {
            return Err("Wait for accepted export jobs before replacing the output service".into());
        }
        for project in &mut self.projects {
            project.exchange.set_backend(factory())?;
        }
        self.export_backends = Some(factory);
        Ok(())
    }
    pub fn set_print_backends(
        &mut self,
        factory: crate::print::PrintBackendFactory,
    ) -> Result<(), String> {
        if self
            .projects
            .iter()
            .any(|p| p.print.pending() || p.plate_jobs.busy())
        {
            return Err("Wait for accepted print jobs before replacing the print service".into());
        }
        for project in &mut self.projects {
            project.print.set_backend(factory())?;
            project.plate_jobs.set_backend(None);
        }
        self.print_backends = Some(factory);
        Ok(())
    }
    fn export_io_allowed(&self) -> bool {
        !self.file_busy()
            && self.file_action.is_none()
            && self.replacement.is_none()
            && !self.recovery_open
    }
    fn export_controls_clear(&self) -> bool {
        let project = self.current();
        !project.plate.dirty()
            && !project.editor.dirty()
            && !project.sketch.has_pending_edits()
            && !project.drawings.dirty()
    }
    fn export_blocks(&self, command: Command) -> bool {
        let p = self.current();
        (p.exchange.dirty() || p.plate.dirty())
            && !matches!(
                command,
                Command::Apply
                    | Command::Discard
                    | Command::Mode(Mode::Export)
                    | Command::KeyboardShortcuts
                    | Command::Measure
                    | Command::New
                    | Command::NewWindow
            )
            && (p.plate.dirty()
                || !matches!(
                    command,
                    Command::Export(
                        crate::exchange::ExportTool::SaveSet
                            | crate::exchange::ExportTool::Discard
                            | crate::exchange::ExportTool::Cancel
                    )
                ))
    }
    pub fn set_repair_set_checker(
        &mut self,
        checker: crate::reference_repair_set::RepairSetChecker,
    ) {
        for project in &mut self.projects {
            project.sketch.set_repair_set_checker(checker.clone());
        }
        self.repair_set_checker = Some(checker);
    }
    pub fn set_sketch_queries(&mut self, factory: crate::sketch_evaluation::RegionQueryFactory) {
        for project in &mut self.projects {
            project.sketch.set_query_factory(factory.clone());
        }
        self.sketch_queries = Some(factory);
    }
    pub fn set_external_query_backends(
        &mut self,
        factory: crate::external_references::ExternalQueryBackendFactory,
    ) -> Result<(), String> {
        let backends = self
            .projects
            .iter()
            .map(|_| factory())
            .collect::<Result<Vec<_>, _>>()?;
        for (project, backend) in self.projects.iter_mut().zip(backends) {
            project.sketch.set_external_query_backend(backend);
        }
        self.external_queries = Some(factory);
        Ok(())
    }
    pub fn set_measurement_backends(
        &mut self,
        factory: crate::inspection::MeasurementBackendFactory,
    ) {
        for p in &mut self.projects {
            p.sketch.measurement.set_factory(factory.clone());
        }
        self.measurement_backends = Some(factory);
    }
    pub fn set_assembly_query_backends(
        &mut self,
        factory: crate::assembly::AssemblyInspectionBackendFactory,
    ) {
        for project in &mut self.projects {
            project.sketch.set_assembly_query_factory(factory.clone());
        }
        self.assembly_queries = Some(factory);
    }
    /// Tab to show when `command` starts in `mode`: the originating
    /// workbench when it offers the command, else its declared home or first tab offering
    /// it, else the current tab within the same mode (CAD-162).
    fn workbench_tab(&self, mode: Mode, command: Command) -> usize {
        let current = (self.mode == mode).then_some(self.tab);
        self.registry
            .workbench_tab(mode, command, current)
            .or(current)
            .unwrap_or(0)
    }
    /// Ribbon highlight for the specialized tool whose form is open.
    fn tool_active(&self, command: Command) -> bool {
        if let Command::Extension(id) = command
            && crate::registry::force_tool(id)
        {
            return self.force_workspace_active() && self.current().simulation.active(id);
        }
        if let Command::Extension(id) = command
            && let Some(panel) = studio::Panel::from_action(id)
        {
            return self.current().studio.panel == panel;
        }
        if let Command::EquipmentPreset(kind) = command {
            return self.current().sketch.equipment_kind() == Some(kind);
        }
        if let Command::WoodPreset(preset) = command
            && preset != crate::wood_navigation::Preset::Hardware
        {
            return self.current().sketch.wood_preset() == Some(preset);
        }
        if command == Command::Extension("library") {
            return self.current().sketch.symbol_library_active();
        }
        if let Command::Modeling(tool) = command
            && let Some(kind) = tool.fdm_kind()
        {
            return self.current().sketch.fdm_aid_kind() == Some(kind);
        }
        if command == Command::Modeling(crate::modeling::ModelingTool::Plant)
            && matches!(self.active_tool, Some((project, Command::PlantPreset(_))) if project == self.active)
        {
            return self.current().sketch.model_creation_form_active();
        }
        self.active_tool == Some((self.active, command))
            && match command {
                Command::Modeling(_) | Command::PlantPreset(_) | Command::WoodPreset(_) => {
                    self.current().sketch.model_creation_form_active()
                }
                Command::SheetFlange | Command::SheetMarks | Command::SheetFasteners => {
                    self.current().sketch.model_active()
                }
                Command::Drawing(_) => {
                    let drawings = &self.current().drawings;
                    drawings.dirty() || drawings.placing()
                }
                _ => false,
            }
    }
    /// Enter or a plain viewport right-click ends the active Model tool
    /// (CAD-413): a complete form applies as Apply does (once a preview that
    /// is still building is ready); an incomplete one ends without changes.
    /// A handle drag or point pick in progress is left alone.
    fn end_model_tool(&mut self) {
        let project = self.current_mut();
        if project.sketch.model_gesture_active() || project.sketch.model_uses_explicit_apply() {
            return;
        }
        if project
            .sketch
            .arm_model_confirmation(&project.session, &project.resources)
        {
            return;
        }
        if project
            .sketch
            .model_can_apply(&project.session, &project.resources)
        {
            self.execute(Command::Apply, &[], Channel::Ui);
            return;
        }
        let label = project.sketch.model_label();
        project.sketch.cancel_model();
        self.message = crate::localization::localized_format!(
            "{label} ended · nothing to apply · right-click repeats it",
            "{label} beendet · keine Änderungen · Rechtsklick wiederholt den Befehl"
        );
        self.message_error = false;
    }
    /// A plain right-click in the Model viewport with no tool active restarts
    /// the last Model tool with its repeatable settings (CAD-413).
    fn repeat_model_tool(&mut self) {
        let Some((project, command)) = self.last_model_tool.filter(|(p, _)| *p == self.active)
        else {
            return;
        };
        let _ = project;
        if self.mode != Mode::Model || self.current().sketch.has_pending_edits() {
            return;
        }
        if !self.enabled(command) {
            self.message = crate::localization::localized_format!(
                "{} cannot restart here · select what it works on first",
                "{} kann hier erst nach Auswahl eines passenden Elements erneut gestartet werden",
                self.command_label(command)
            );
            self.message_error = true;
            return;
        }
        self.execute(command, &[], Channel::Ui);
        if self.message_error {
            return;
        }
        if let Some(settings) = self.last_model_settings.clone() {
            self.current_mut()
                .sketch
                .restore_model_tool_settings(&settings);
        }
        self.message = crate::localization::localized_format!(
            "{} repeated · {}",
            "{} wiederholt · {}",
            self.command_label(command),
            self.message
        );
    }
    fn command_label(&self, command: Command) -> String {
        self.registry
            .tools
            .iter()
            .find(|t| t.action == command)
            .map_or_else(|| "Tool".into(), |t| t.label.to_string())
    }
    fn close_measurement(&mut self) {
        let p = self.current_mut();
        p.sketch.measurement.close();
        let (mode, tab) = p.measure_return_view.take().unwrap_or((Mode::Model, 0));
        self.mode = mode;
        self.tab = tab;
    }
    fn activate_project(&mut self, index: usize) {
        if index == self.active {
            return;
        }
        if index != self.active && self.current().sketch.measurement.active() {
            self.close_measurement();
        }
        self.remember_current_view();
        self.leave_project_status();
        self.active = index;
        self.restore_current_view();
        self.enter_project_status();
    }
    /// Keep the status line with the project that produced it, so another
    /// project never appears to confirm its receipts.
    fn leave_project_status(&mut self) {
        let status = (std::mem::take(&mut self.message), self.message_error);
        self.message_error = false;
        if !self.welcome
            && let Some(leaving) = self.projects.get_mut(self.active)
        {
            leaving.status = Some(status).filter(|(message, _)| !message.is_empty());
        }
    }
    /// Show the newly active project's own last status, or say which
    /// project is now active.
    fn enter_project_status(&mut self) {
        (self.message, self.message_error) = self
            .current_mut()
            .status
            .take()
            .unwrap_or_else(|| (format!("Switched to {}", self.current().title()), false));
    }
    fn measurement_blocks(&self, command: Command) -> bool {
        self.current().sketch.measurement.active()
            && matches!(
                command,
                Command::Apply
                    | Command::Discard
                    | Command::Preview
                    | Command::NewSketch
                    | Command::Extension("sketch-3d" | "script-generator")
                    | Command::Engraving
                    | Command::ImportArtwork
                    | Command::Draw(_)
                    | Command::SketchOperation(_)
                    | Command::Modeling(_)
                    | Command::Assembly(_)
                    | Command::Transfer
                    | Command::Construction
                    | Command::Dimension
                    | Command::External(_)
                    | Command::FinishSketch
                    | Command::AbortSketch
                    | Command::FinishCurve
                    | Command::Delete
                    | Command::Extension(
                        "materials"
                            | "place-from-file"
                            | "reference-image"
                            | "place-project"
                            | "include-file"
                            | "open-sketch"
                            | "pick"
                            | "edit-feature"
                            | "constrain"
                    )
            )
    }
    pub fn set_drawing_backends(&mut self, factory: crate::drawings::DrawingBackendFactory) {
        for project in &mut self.projects {
            project.drawings.set_backend_factory(factory.clone());
        }
        self.drawing_backends = Some(factory);
    }
    pub fn current_mut(&mut self) -> &mut Project {
        &mut self.projects[self.active]
    }
    fn drawing_blocks(&self, command: Command) -> bool {
        self.current().drawings.dirty()
            && matches!(
                command,
                Command::Parameter
                    | Command::NewSketch
                    | Command::Extension("sketch-3d" | "script-generator")
                    | Command::Engraving
                    | Command::ImportArtwork
                    | Command::Draw(_)
                    | Command::SketchOperation(_)
                    | Command::External(_)
                    | Command::Construction
                    | Command::Dimension
                    | Command::FinishSketch
                    | Command::Delete
                    | Command::Modeling(_)
                    | Command::Assembly(_)
                    | Command::Transfer
            )
    }
    /// Run a command through the path its ribbon button, shortcut or command
    /// line uses.
    pub fn invoke(
        &mut self,
        command: Command,
        args: &[&str],
        channel: Channel,
    ) -> Result<(), String> {
        // The MCP protocol keeps the language-independent command vocabulary.
        let _language = crate::localization::enter(if channel == Channel::Mcp {
            crate::localization::Language::English
        } else {
            self.language()
        });
        use multicad_core::response_trace as trace;
        let mut span = trace::span(trace::Stage::Preparation, "command");
        if span.is_some() {
            trace::set(&mut span, "command", format!("{command:?}"));
        }
        let result = self.invoke_command(command, args, channel);
        trace::set(&mut span, "ok", result.is_ok());
        result
    }
    fn invoke_command(
        &mut self,
        command: Command,
        args: &[&str],
        channel: Channel,
    ) -> Result<(), String> {
        if let Command::Extension(id @ ("help" | "commands")) = command {
            let query = args.join(" ");
            self.message = if id == "help" && !query.is_empty() {
                let tool = self
                    .registry
                    .resolve(&query)
                    .ok_or_else(|| format!("Unknown command '{query}'. Try commands {query}"))?;
                format!("{}  {}", tool.syntax(), tool.selection_help())
                    .trim()
                    .to_owned()
            } else {
                let matches = self.registry.search(&query);
                if matches.is_empty() {
                    return Err(format!("No commands match '{query}'"));
                }
                matches
                    .into_iter()
                    .map(|t| format!("{} · {}", t.id, t.display_label()))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            self.command_history_open = true;
            return Ok(());
        }
        if let Command::Extension(id @ ("controls" | "press" | "set" | "choose")) = command {
            return self.queue_control(id, args, channel);
        }
        if self.shared_geometry_blocks(command) {
            return Err(
                "Review shared geometry for linked copies before saving the original project"
                    .into(),
            );
        }
        if channel == Channel::Ui
            && let Some(target) = self.parameter_leave_target(command)
            && self.guard_parameter_leave(target)
        {
            return Ok(());
        }
        if command == Command::CloseProject {
            return self.request_close_project();
        }
        if command == Command::Extension("place-hardware") && self.current().pending_edits() {
            return Err("Apply or discard the active edits before placing hardware".into());
        }
        if self.mode == Mode::Parameters
            && self.tab == 0
            && matches!(
                command,
                Command::Mode(_)
                    | Command::Save
                    | Command::SaveAs
                    | Command::Extension("materials" | "script-generator")
            )
        {
            let project = self.current_mut();
            project.editor.commit_file_info(&mut project.session)?;
        }
        if matches!(
            command,
            Command::ArchitectureCategory(_) | Command::ArchitectureParent
        ) && !args.is_empty()
        {
            return Err("Architecture navigation does not accept arguments".into());
        }
        match command {
            Command::ArchitectureCategory(category) => {
                return self.navigate_architecture(Some(category));
            }
            Command::ArchitectureParent => return self.navigate_architecture(None),
            _ => {}
        }
        let equipment_preset = match command {
            Command::EquipmentPreset(kind) => Some(kind),
            _ => None,
        };
        let plant_preset = match command {
            Command::PlantPreset(kind) => Some(kind),
            _ => None,
        };
        let wood_preset = match command {
            Command::WoodPreset(preset) => Some(preset),
            _ => None,
        };
        // Boolean menu entries are the Boolean tool with a preset operation;
        // the plain Boolean command restores the default.
        let command = match command {
            Command::WoodPreset(preset) => Command::Modeling(preset.tool()),
            Command::EquipmentPreset(_) => {
                Command::Modeling(crate::modeling::ModelingTool::Equipment)
            }
            Command::PlantPreset(_) => Command::Modeling(crate::modeling::ModelingTool::Plant),
            Command::BooleanOperation(operation) => {
                self.current_mut()
                    .sketch
                    .set_boolean_preset(Some(operation));
                Command::Modeling(crate::modeling::ModelingTool::Boolean)
            }
            Command::Modeling(crate::modeling::ModelingTool::Boolean) => {
                self.current_mut().sketch.set_boolean_preset(None);
                command
            }
            other => other,
        };
        if self.welcome
            && !matches!(
                command,
                Command::New
                    | Command::NewWindow
                    | Command::Open
                    | Command::RecoverProjects
                    | Command::Examples
                    | Command::KeyboardShortcuts
            )
        {
            return Err("Create or open a project first".into());
        }
        if !self.welcome
            && !matches!(
                command,
                Command::Open
                    | Command::Save
                    | Command::SaveAs
                    | Command::ImportSource
                    | Command::RecoverProjects
                    | Command::Examples
                    | Command::RecoverySnapshot
                    | Command::NewWindow
            )
        {
            self.cancel_pending_view_restore();
        }
        if self.current().sketch.measurement.active()
            && matches!(
                command,
                Command::Drawing(_) | Command::Export(_) | Command::Print(_)
            )
        {
            self.close_measurement();
        }
        if let Command::Extension(id @ ("list" | "use-project")) = command {
            return self.select_command(id, args, channel);
        }
        if let Command::Extension(id @ ("camera" | "paper" | "path" | "at" | "cutaway")) = command {
            if id != "camera" && self.current().sketch.measurement.active() {
                return Err("Close Measure before editing geometry".into());
            }
            return self.spatial_command(id, args, channel);
        }
        if command == Command::Extension("pick")
            && channel == Channel::CommandLine
            && self.current().sketch.measurement.active()
            && matches!(args.first(), Some(&("face" | "edge" | "vertex")))
        {
            return self.select_command("pick", args, channel);
        }
        if self.measurement_blocks(command) {
            return Err(
                "Close Measure before editing geometry; inspection leaves pending tools unchanged"
                    .into(),
            );
        }
        if !matches!(
            command,
            Command::Apply | Command::Preview | Command::Discard | Command::Extension("library")
        ) {
            self.current_mut().sketch.close_symbol_browser();
        }
        if command != Command::Extension("drawing-pdf") && self.export_blocks(command) {
            return Err("Save or discard export-set edits first".into());
        }
        if self.drawing_blocks(command) {
            return Err("Apply or discard the drawing page edits first".into());
        }
        let project = self.current_mut();
        project.editor.sync_clean_session(&project.session);
        if project.sketch.material_library().dirty()
            && matches!(command, Command::Mode(_) | Command::Parameter)
        {
            return Err(
                "Apply or discard material and stock edits before changing workspace or parameters"
                    .into(),
            );
        }
        if let Command::Extension(id @ ("open-sketch" | "pick" | "edit-feature" | "constrain")) =
            command
        {
            return self.select_command(id, args, channel);
        }
        if channel == Channel::CommandLine
            && args.is_empty()
            && project.sketch.mechanical_import_active()
            && matches!(
                command,
                Command::Preview | Command::Apply | Command::Discard
            )
        {
            let message = project
                .sketch
                .command_mechanical(&mut project.session, command)?;
            if command == Command::Apply {
                project.editor.reload(&project.session);
            }
            self.message = message;
            return Ok(());
        }
        if args.is_empty()
            && channel == Channel::CommandLine
            && let Some(message) = project
                .sketch
                .constraint_command(&mut project.session, command)?
        {
            self.message = message;
            return Ok(());
        }
        if let Command::SketchOperation(tool) = command
            && !args.is_empty()
        {
            if channel != Channel::CommandLine || !self.enabled(command) {
                return Err(tool.usage());
            }
            let p = self.current_mut();
            p.sketch
                .command_operation(&p.session, tool, args, channel)?;
            self.message = "Sketch edit preview requested · Apply when ready or discard".into();
            return Ok(());
        }
        if let Command::Modeling(tool) = command
            && !args.is_empty()
            && !matches!(
                tool,
                crate::modeling::ModelingTool::Box
                    | crate::modeling::ModelingTool::Cylinder
                    | crate::modeling::ModelingTool::Sphere
            )
        {
            return Err(tool.usage().into());
        }
        if let Command::Assembly(tool) = command
            && !args.is_empty()
        {
            return Err(tool.usage().into());
        }
        if self.current().sketch.generator.is_some() && command == Command::Mode(Mode::Motion) {
            return Err("Apply or discard the script before opening Simulation".into());
        }
        if (self.current().sketch.model_interaction_active()
            || self.current().sketch.hierarchy_tool_active())
            && matches!(
                command,
                Command::Parameter
                    | Command::Mode(
                        Mode::Parameters
                            | Mode::Sketch
                            | Mode::Drawings
                            | Mode::Render
                            | Mode::Export
                    )
            )
        {
            return Err(
                "Apply or cancel the modeling tool before changing workspace or parameters".into(),
            );
        }
        if channel == Channel::CommandLine && command.file_destination() && !args.is_empty() {
            return self.invoke_file_path(command, args);
        }
        if !args.is_empty()
            && !matches!(
                command,
                Command::Parameter
                    | Command::Modeling(_)
                    | Command::NewSketch
                    | Command::Draw(_)
                    | Command::Dimension
                    | Command::Export(_)
            )
        {
            return Err("This command does not accept arguments yet".into());
        }
        if self.mode == Mode::Model && self.current().sketch.spatial_active() {
            use crate::sketch_editor::DrawTool;
            match command {
                Command::Draw(tool @ (DrawTool::Line | DrawTool::Polyline | DrawTool::Arc))
                    if args.is_empty() =>
                {
                    return self
                        .current_mut()
                        .sketch
                        .spatial_path_tool(tool == DrawTool::Arc);
                }
                Command::Draw(_) | Command::SketchSelect | Command::Construction
                    if args.is_empty() =>
                {
                    let p = self.current_mut();
                    p.sketch.start_workplane(&mut p.session, None)?;
                    self.mode = Mode::Sketch;
                    self.tab = 0;
                }
                _ => {}
            }
        }
        match command {
            Command::BooleanOperation(_)
            | Command::EquipmentPreset(_)
            | Command::PlantPreset(_)
            | Command::WoodPreset(_) => {
                unreachable!("normalized to a modeling tool above")
            }
            Command::ArchitectureCategory(_) | Command::ArchitectureParent => {
                unreachable!("handled as source-neutral navigation above")
            }
            Command::Measure => {
                if self.current().sketch.measurement.active() {
                    self.close_measurement();
                } else {
                    let view = (self.mode, self.tab);
                    let p = self.current_mut();
                    p.measure_return_view = Some(view);
                    p.sketch.cancel_gizmo_reference_pick();
                    p.sketch.measurement.open();
                    self.mode = Mode::Model;
                    self.tab = 0;
                }
                self.message =
                    "Measure current B-rep geometry · choose A and B in Inspector".into();
            }
            Command::External(tool) => {
                if !args.is_empty() {
                    return Err("Choose this reference tool, select a current native source in the viewport, then Preview and Apply".into());
                }
                if self.mode != Mode::Sketch || self.current().editor.dirty() {
                    return Err("Open a sketch and finish pending parameter edits before selecting external references".into());
                }
                let p = self.current_mut();
                p.sketch.begin_external(&p.session, tool)?;
                if let Some(index) = self
                    .registry
                    .workspace(Mode::Sketch)
                    .tabs
                    .iter()
                    .position(|tab| tab.tools.contains(&tool.id()))
                {
                    self.tab = index;
                }
                self.message = crate::localization::localized_format!(
                    "{} · select exact native geometry",
                    "{} · exakte Geometrie auswählen",
                    tool.label()
                );
            }
            Command::Export(tool) => {
                if self.current().editor.dirty()
                    || self.current().sketch.has_pending_edits()
                    || self.current().drawings.dirty()
                {
                    return Err(
                        "Apply or discard other pending edits before changing export sets".into(),
                    );
                }
                if args.len() > 1
                    || (!args.is_empty()
                        && !matches!(
                            tool,
                            crate::exchange::ExportTool::Run
                                | crate::exchange::ExportTool::ScheduleCsv
                        ))
                {
                    return Err("Only Run export set accepts one absolute output directory, and Schedule CSV one absolute .csv path".into());
                }
                if matches!(
                    tool,
                    crate::exchange::ExportTool::Preview
                        | crate::exchange::ExportTool::Run
                        | crate::exchange::ExportTool::ScheduleCsv
                ) && !self.export_io_allowed()
                {
                    return Err("Finish the file operation before starting an export job".into());
                }
                if self.mode == Mode::Sketch {
                    self.current_mut().sketch.finish()?;
                }
                self.capture_export_selection();
                let p = self.current_mut();
                let message =
                    p.exchange
                        .execute(&mut p.session, tool, args.first().copied(), channel)?;
                p.plate_active = false;
                self.mode = Mode::Export;
                self.tab = 0;
                self.message = message;
                self.start_schedule_save();
            }
            Command::Print(tool) => self.invoke_print(tool, channel)?,
            Command::Drawing(tool) => {
                if self.current().editor.dirty() || self.current().sketch.has_pending_edits() {
                    return Err(
                        "Apply or discard the other pending edits before changing drawings".into(),
                    );
                }
                let p = self.current_mut();
                if matches!(
                    tool,
                    crate::drawings::DrawingTool::AddView
                        | crate::drawings::DrawingTool::StandardViews
                ) {
                    let selection = p.sketch.export_selection(p.session.document());
                    p.drawings.set_model_selection(selection);
                }
                p.drawings.invoke(&mut p.session, tool, channel)?;
                // Page Apply / Discard finish the current task in place.
                let keep = self.mode == Mode::Drawings
                    && matches!(
                        tool,
                        crate::drawings::DrawingTool::Apply | crate::drawings::DrawingTool::Discard
                    );
                self.tab = if keep {
                    self.tab
                } else {
                    self.workbench_tab(Mode::Drawings, command)
                };
                self.mode = Mode::Drawings;
                self.active_tool = Some((self.active, command));
                self.message = crate::localization::localized_format!(
                    "{} · revision {}",
                    "{} · Revision {}",
                    tool.label(),
                    self.current().session.revision()
                );
            }
            Command::KeyboardShortcuts => self.shortcut_help = true,
            Command::Parameter => {
                if args.is_empty() && matches!(channel, Channel::Ui | Channel::CommandLine) {
                    if self.current().sketch.measurement.active() {
                        self.current_mut().sketch.measurement.close();
                        self.current_mut().measure_return_view = None;
                    }
                    self.mode = Mode::Parameters;
                    self.tab = project::PARAMETERS_TAB;
                    self.message = "Enter or edit a parameter in the table".into();
                    return Ok(());
                }
                if args.len() < 3 {
                    return Err("Usage: param <name> <unit> <expression>".into());
                }
                if self.current().editor.dirty() {
                    return Err("Apply or discard the existing draft first".into());
                }
                let p = self.current_mut();
                let index = p
                    .editor
                    .rows
                    .iter()
                    .position(|r| r.name == args[0])
                    .unwrap_or(p.editor.rows.len() - 1);
                let row = &mut p.editor.rows[index];
                row.name = args[0].into();
                row.unit = args[1].into();
                row.expression = args[2..].join(" ");
                p.editor.ensure_blank_row();
                p.editor
                    .apply(&mut p.session, channel)
                    .map_err(|e| p.editor.error_text(&e))?;
                self.message = "Parameter committed through shared command API".into();
            }
            Command::Mode(mode) => {
                if mode == Mode::Render
                    && self.mode != mode
                    && self.current().pending_edits()
                    && !self.current().studio.pending()
                {
                    return Err("Finish the current edits before opening Render".into());
                }
                if mode == Mode::Export
                    && self.mode != Mode::Export
                    && self.current().pending_edits()
                {
                    return Err("Finish the current edits before opening Project Export".into());
                }
                self.current_mut().sketch.close_symbol_browser();
                if mode != Mode::Motion {
                    self.current_mut().sketch.close_saved_motion();
                }
                if !matches!(mode, Mode::Sketch | Mode::Model | Mode::Motion)
                    && self.current().sketch.measurement.active()
                {
                    self.current_mut().sketch.measurement.close();
                    self.current_mut().measure_return_view = None;
                }
                if self.mode == Mode::Sketch && mode != Mode::Sketch {
                    self.current_mut().sketch.finish()?;
                }
                if mode == Mode::Export {
                    self.capture_export_selection();
                }
                self.mode = mode;
                self.tab = 0;
            }
            Command::Preview if self.current().sketch.generator.is_some() => {
                let p = self.current_mut();
                let editor = p.sketch.generator.as_mut().expect("active generator");
                if let Err(error) = editor.run(&p.session, &p.resources, channel) {
                    editor.fail(error.clone());
                    return Err(error);
                }
            }
            Command::Apply if self.current().sketch.generator.is_some() => {
                let p = self.current_mut();
                let (id, back) = p
                    .sketch
                    .apply_generator(&mut p.session, &p.resources, channel)?;
                p.selected_script = Some(id);
                p.editor.reload(&p.session);
                if back {
                    self.mode = Mode::Parameters;
                    self.tab = 0;
                }
                self.message = crate::localization::text("Generated plate saved.").into();
            }
            Command::Apply if self.current().sketch.image_active() => {
                let p = self.current_mut();
                p.sketch.apply_image(&mut p.session, false)?;
                p.editor.reload(&p.session);
            }
            Command::Discard if self.current().sketch.generator.is_some() => {
                let editor = self.current_mut().sketch.generator.take().unwrap();
                if editor.from_project {
                    self.mode = Mode::Parameters;
                    self.tab = 0;
                }
            }
            Command::Discard
                if self.current().sketch.image_active()
                    || self.current().sketch.spatial_active() =>
            {
                self.current_mut().sketch.cancel_model()
            }
            Command::Apply if self.current().sketch.spatial_active() => {
                let p = self.current_mut();
                p.sketch.apply_spatial(&mut p.session)?;
                p.editor.reload(&p.session);
            }
            Command::Apply => {
                if self.current().sketch.material_library().dirty() {
                    let p = self.current_mut();
                    let library = p.sketch.material_library_mut();
                    library.confirm(&mut p.session, &p.resources, channel)?;
                    self.message = if library.pending() {
                        "Checking affected geometry…".into()
                    } else {
                        p.editor.reload(&p.session);
                        "Shared definition applied".into()
                    };
                    return Ok(());
                }
                if self.current().sketch.external_pending() {
                    let p = self.current_mut();
                    p.sketch.apply_external(&mut p.session)?;
                    self.message = "External reference applied · one undoable source edit".into();
                    return Ok(());
                }
                if self.mode == Mode::Export {
                    let p = self.current_mut();
                    self.message = if p.plate_active {
                        p.plate.save(&mut p.session, channel)?
                    } else {
                        p.exchange.save(&mut p.session, channel)?
                    };
                    return Ok(());
                }
                if self.mode == Mode::Drawings {
                    let p = self.current_mut();
                    p.drawings.invoke(
                        &mut p.session,
                        crate::drawings::DrawingTool::Apply,
                        channel,
                    )?;
                    self.message = "Drawing page applied".into();
                    return Ok(());
                }
                let p = self.current_mut();
                if p.sketch.model_active() {
                    let label = crate::localization::text(p.sketch.model_label());
                    p.sketch.apply_model(&mut p.session, &p.resources)?;
                    p.sheet_pattern.set_authoring(false);
                    p.editor.reload(&p.session);
                    self.message = crate::localization::localized_format!(
                        "{label} applied · one undoable source edit",
                        "{label} übernommen · ein rückgängig machbarer Bearbeitungsschritt"
                    );
                    return Ok(());
                }
                p.editor
                    .apply(&mut p.session, channel)
                    .map_err(|e| p.editor.error_text(&e))?;
                self.message = crate::localization::localized_format!(
                    "Applied one transaction · revision {}",
                    "Ein Vorgang übernommen · Revision {}",
                    self.current().session.revision()
                );
            }
            Command::Discard => {
                if self.current().sketch.hierarchy_tool_active() {
                    self.current_mut().sketch.cancel_hierarchy_tool();
                    self.message = "Assembly draft discarded · document unchanged".into();
                    return Ok(());
                }
                if self.current().sketch.symbol_library_active() {
                    self.current_mut().sketch.close_symbol_browser();
                    self.message = "Symbol library closed · document unchanged".into();
                    return Ok(());
                }
                if self.current().sketch.material_library().dirty() {
                    let p = self.current_mut();
                    p.sketch.material_library_mut().discard(&p.session);
                    self.message = "Material/stock draft discarded · document unchanged".into();
                    return Ok(());
                }
                if self.current().sketch.external_pending()
                    || self.current().sketch.external_active()
                {
                    self.current_mut().sketch.discard_external();
                    self.message = "External reference cancelled · document unchanged".into();
                    return Ok(());
                }
                if self.mode == Mode::Export {
                    let p = self.current_mut();
                    if p.plate_active {
                        p.plate.discard(&p.session);
                        p.plate_active = p.plate.selected().is_some();
                        self.message = "Print plate edits discarded".into();
                    } else {
                        p.exchange.discard(&p.session);
                        self.message = "Export-set draft discarded".into();
                    }
                    return Ok(());
                }
                if self.mode == Mode::Drawings {
                    let p = self.current_mut();
                    p.drawings.invoke(
                        &mut p.session,
                        crate::drawings::DrawingTool::Discard,
                        channel,
                    )?;
                    self.message = "Drawing page edits discarded".into();
                    return Ok(());
                }
                let p = self.current_mut();
                if p.sketch.cancel_model_stock() {
                    self.message = "Stock draft cancelled · modeling inputs kept".into();
                    return Ok(());
                }
                if p.sketch.model_interaction_active() {
                    p.sketch.cancel_model();
                    self.message = "Unapplied modeling controls discarded".into();
                    return Ok(());
                }
                p.editor.reload(&p.session);
                self.message = "Unapplied parameter edits discarded".into();
            }
            Command::Preview => {
                if self.current().sketch.material_library().dirty() {
                    let p = self.current_mut();
                    p.sketch.material_library_mut().refresh_preview(
                        &p.session,
                        &p.resources,
                        channel,
                    )?;
                    self.message =
                        "Checking affected material/stock geometry · document unchanged".into();
                    return Ok(());
                }
                if self.current().sketch.external_pending() {
                    return Err("Apply or discard the checked reference preview first".into());
                }
                if self.current().sketch.external_active() {
                    let p = self.current_mut();
                    p.sketch
                        .preview_external(&p.session, &p.resources, channel)?;
                    self.message = "Checked external reference preview · source unchanged".into();
                    return Ok(());
                }
                let p = self.current_mut();
                if p.sketch.model_active() {
                    p.sketch.preview_model(&p.session, &p.resources, channel)?;
                    self.message = if p.sketch.primitive_form_active() {
                        String::new()
                    } else {
                        building_preview_status(p.sketch.model_label())
                    };
                    return Ok(());
                }
                p.editor.refresh_preview(&p.session);
                if let Some(error) = &p.editor.error {
                    return Err(p.editor.error_text(error));
                }
                self.message = "Validated parameter preview; committed document unchanged".into();
            }
            Command::Undo | Command::Redo => {
                if self.current().pending_edits() {
                    return Err("Apply or cancel pending edits before Undo/Redo".into());
                }
                let p = self.current_mut();
                let rev = p.session.revision();
                if command == Command::Undo {
                    p.session
                        .undo_with_resources(rev, Actor::local(channel), &mut p.resources)
                } else {
                    p.session
                        .redo_with_resources(rev, Actor::local(channel), &mut p.resources)
                }
                .map_err(|e| e.to_string())?;
                p.editor.reload(&p.session);
                p.simulation.sync_study(&p.session);
                p.studio.refresh(&p.session)?;
                self.message = "Document history restored".into();
            }
            Command::New => {
                let name = if self.welcome {
                    "Untitled".into()
                } else {
                    format!("Untitled {}", self.projects.len() + 1)
                };
                let project = Project::new(Document::new(name).map_err(|e| e.to_string())?)?;
                if !self.welcome {
                    if self.current().sketch.measurement.active() {
                        self.close_measurement();
                    }
                    self.remember_current_view();
                }
                self.leave_project_status();
                self.discard_welcome_placeholder();
                self.projects.push(project);
                self.active = self.projects.len() - 1;
                self.mode = Mode::Parameters;
                self.tab = 0;
                self.message = crate::localization::localized_format!(
                    "Created {}",
                    "{} erstellt",
                    self.current().title()
                );
            }
            Command::CloseProject => unreachable!("handled before project commands"),
            Command::NewWindow => {
                std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
                    .spawn()
                    .map_err(|e| e.to_string())?;
            }
            Command::Save | Command::SaveAs => {
                if self.current().pending_edits() {
                    return Err("Apply or cancel pending edits before saving".into());
                }
                if command == Command::Save
                    && self.current().file_stamp.is_some()
                    && self.current().path.is_some()
                {
                    self.save_to(self.current().path.clone().unwrap())?;
                } else {
                    self.file_path = self
                        .current()
                        .path
                        .as_ref()
                        .and_then(|p| p.file_name().map(|n| (p, n)))
                        .map(|(p, n)| {
                            p.with_file_name(multicad_core::project_path::project_file_name(
                                &n.to_string_lossy(),
                            ))
                            .to_string_lossy()
                            .into_owned()
                        })
                        .unwrap_or_else(|| "Untitled.tcd".into());
                    self.file_document = Some(self.current().local_id);
                    self.file_action = Some(FileAction::Save);
                    self.picker_started = false;
                    self.replacement = None;
                }
            }
            Command::ExportViewportPng => self.begin_viewport_png(args)?,
            Command::Import => {
                if self.current().pending_edits() || self.file_busy() || self.file_action.is_some()
                {
                    return Err("Apply or cancel pending edits and finish the current file operation before importing".into());
                }
                self.import_open = true;
            }
            Command::ImportArtwork => {
                if self.current().pending_edits() {
                    return Err("Apply or discard pending edits before importing artwork".into());
                }
                if self.file_busy() || self.file_action.is_some() {
                    return Err("Complete the current file operation first".into());
                }
                self.file_action = Some(FileAction::Artwork);
                self.file_document = Some(self.current().local_id);
                self.file_path.clear();
                self.picker_started = false;
                self.replacement = None;
                self.message = "Choose a DXF or SVG file".into();
            }
            Command::Extension("place-from-file") => self.open_mesh_picker()?,
            Command::Extension("reference-image") => {
                self.file_action = Some(FileAction::ReferenceImage);
                self.file_document = Some(self.current().local_id);
                self.file_path.clear();
                self.picker_started = false;
                self.replacement = None;
            }
            Command::Extension("place-project" | "include-file") => self
                .open_project_reference_picker(
                    if command == Command::Extension("include-file") {
                        FileAction::IncludeFile(channel)
                    } else {
                        FileAction::PlaceProject(channel)
                    },
                )?,
            Command::Open | Command::ImportSource => {
                self.picker_started = false;
                self.file_document = None;
                self.file_action = Some(if command == Command::Open {
                    FileAction::Open
                } else {
                    FileAction::Import
                });
                self.file_path.clear();
                self.replacement = None;
            }
            Command::RecoverProjects => {
                self.recovery_open = true;
                self.discover_recoveries()?;
            }
            Command::Examples => {
                self.examples.open = true;
                self.reload_examples();
            }
            Command::RecoverySnapshot => self.snapshot_now(self.active)?,
            Command::Extension("duplicate") => self.duplicate_model_selection(channel)?,
            Command::Extension(
                "add-to-library" | "mcp-history" | "export-all" | "project-image",
            ) if channel == Channel::Mcp => {
                return Err("Use the local application for this command".into());
            }
            Command::Extension("add-to-library") => self.add_to_library()?,
            Command::Extension("mcp-history") => self.history_open = true,
            Command::Extension("export-all") => self.begin_export_archive_dialog()?,
            Command::Extension("project-image") => self.choose_preview_image()?,
            Command::Extension("materials") => {
                let p = self.current_mut();
                if p.editor.dirty() {
                    return Err("Apply or discard parameter edits before opening materials".into());
                }
                p.sketch.open_materials(&p.session)?;
                self.mode = Mode::Parameters;
                self.tab = project::MATERIALS_TAB;
                self.message =
                    "Project Materials · shared definitions apply through one native-checked transaction"
                        .into();
            }
            Command::Extension("drawing-pdf") => self.open_drawing_pdf()?,
            Command::Extension("symbol" | "library" | "place-hardware") => {
                if command == Command::Extension("library")
                    && self.current().sketch.symbol_active()
                    && !self.current().pending_edits()
                {
                    self.current_mut().sketch.close_symbol_browser();
                    self.message = "Symbol library closed".into();
                    return Ok(());
                }
                if self.current().editor.dirty() {
                    return Err("Apply or discard parameter edits before opening symbols".into());
                }
                use crate::symbols::SymbolTool;
                let tool = match command {
                    Command::Extension("place-hardware") => SymbolTool::HardwareLibrary,
                    Command::Extension("library") => SymbolTool::Library,
                    _ => SymbolTool::Create,
                };
                let installed = self.library.entries.clone();
                let p = self.current_mut();
                p.sketch.set_installed_symbol_library(installed);
                p.sketch
                    .begin_symbol(tool, &p.session, &p.resources, &p.scene, channel)?;
                if tool == SymbolTool::HardwareLibrary {
                    self.tab = self.workbench_tab(Mode::Model, command);
                    self.mode = Mode::Model;
                } else if tool == SymbolTool::Create {
                    self.mode = Mode::Model;
                }
                self.message = match tool {
                    SymbolTool::HardwareLibrary => "Library · choose hardware to place",
                    SymbolTool::Library => "Library · browse parts and symbols",
                    _ => "Symbols · embedded definitions and explicit library revisions",
                }
                .into();
            }
            Command::Extension(id @ ("appearance" | "render-view" | "blender")) => {
                self.invoke_render_view(id, channel)?;
            }
            Command::Extension(
                id @ (mechanical_imports::IMPORT_STEP
                | mechanical_imports::IMPORT_KICAD
                | mechanical_imports::IMPORT_UPDATE),
            ) => self.request_mechanical_import(id)?,
            Command::Extension("print-plate") => self.begin_print_plate()?,
            Command::Extension("cut-list") => self.open_panel_cut_list(args, channel)?,
            Command::Extension("ground") => self.edit_ground(channel)?,
            Command::Extension("settings") => {
                self.settings_centering |= !self.settings_open;
                self.settings_open = true;
                self.message = "Settings opened".into();
            }
            Command::Extension(id) if crate::materials::is_new_definition(id) => {
                if !self.enabled(command) {
                    return Err("Open Project Materials and finish the current edit first".into());
                }
                let project = self.current_mut();
                project
                    .sketch
                    .material_library_mut()
                    .create_definition(&project.session, id)?;
            }
            Command::Extension("script-generator") => {
                if self.current().pending_edits() || self.file_busy() {
                    return Err(
                        "Apply or discard pending edits before opening the script generator".into(),
                    );
                }
                let backend = self
                    .model_backends
                    .as_ref()
                    .ok_or("Native model preview is unavailable")?();
                let root = self.script_root.clone();
                let scripts =
                    self.mode == Mode::Parameters && self.tab == 0 && self.current().scripts_view;
                let p = self.current_mut();
                p.sketch.begin_generator(
                    &p.session,
                    backend,
                    root,
                    scripts.then_some(p.selected_script),
                )?;
                self.mode = Mode::Model;
                self.tab = 0;
            }
            Command::Extension("sketch-3d") => {
                if self.current().pending_edits() || self.file_busy() {
                    return Err("Apply or discard pending edits before opening 3D Sketch".into());
                }
                let p = self.current_mut();
                if p.sketch.picking {
                    p.sketch.cancel();
                }
                p.sketch.begin_spatial(&p.session, None, channel)?;
                self.mode = Mode::Model;
                self.tab = 0;
                self.message = "3D Sketch · click a start point or enter XYZ".into();
            }
            Command::Extension(id) if crate::registry::force_tool(id) => {
                if !args.is_empty() || !self.enabled(command) {
                    return Err(self.current().simulation.hint(id).into());
                }
                self.current_mut().simulation.invoke(id);
            }
            Command::Extension(id) => {
                if let Some(panel) = studio::Panel::from_action(id)
                    && self.mode == Mode::Render
                {
                    self.current_mut().studio.select_panel(panel);
                } else {
                    return Err(format!("The '{id}' module is not installed yet"));
                }
            }
            Command::NewSketch => {
                if self.current().pending_edits() {
                    return Err("Apply or discard pending edits before creating a sketch".into());
                }
                if args.is_empty() {
                    let p = self.current_mut();
                    if p.sheet_pattern.active() {
                        p.sheet_pattern.begin_pick(channel)?;
                        self.message = "Sketch · choose a flat face on the sheet".into();
                        return Ok(());
                    }
                    p.sketch.begin_model_sketch(&mut p.session, channel)?;
                } else {
                    if args.len() > 3 || (args.len() != 1 && channel != Channel::CommandLine) {
                        return Err("Usage: new-sketch xy|xz|yz [OFFSET_MM [ROTATION_DEG]]".into());
                    }
                    let datum = multicad_core::sketch::Datum::parse(args[0])
                        .ok_or("Choose xy, xz or yz")?;
                    let p = self.current_mut();
                    if args.len() == 1 {
                        p.sketch.create(&mut p.session, datum, channel)?;
                    } else {
                        let number = |n| {
                            args.get(n)
                                .copied()
                                .unwrap_or("0")
                                .parse::<f64>()
                                .ok()
                                .filter(|v| v.is_finite())
                                .ok_or("Use finite plane offset and rotation")
                        };
                        let options = multicad_core::sketch::PlaneOptions {
                            normal_offset_mm: number(1)?,
                            angle_rad: number(2)?.to_radians(),
                        };
                        p.sketch
                            .create_with_options(&mut p.session, datum, options, channel)?;
                    }
                    p.sheet_pattern.close();
                }
                self.mode = Mode::Sketch;
                self.tab = 0;
            }
            Command::Engraving => {
                if self.current().pending_edits() {
                    return Err(
                        "Apply or discard pending edits before creating an engraving sketch".into(),
                    );
                }
                let p = self.current_mut();
                p.sketch.begin_engraving(&mut p.session, channel)?;
                self.mode = Mode::Sketch;
                self.tab = 0;
            }
            Command::Draw(tool) => {
                if !self.enabled(command) {
                    return Err(
                        "Open a sketch and apply or cancel pending edits before drawing".into(),
                    );
                }
                if args.is_empty() {
                    self.current_mut().sketch.set_tool(tool)?;
                } else if channel == Channel::CommandLine
                    && (tool.corner() || tool == crate::sketch_editor::DrawTool::Text)
                {
                    let p = self.current_mut();
                    p.sketch
                        .command_detail(&mut p.session, tool, args, channel)?;
                } else {
                    let request = tool.parse(args, self.current().sketch.construction())?;
                    let p = self.current_mut();
                    p.sketch.draw(&mut p.session, &request, channel)?;
                }
            }
            Command::SketchSelect => {
                if self.mode != Mode::Sketch || !self.current().sketch.editing {
                    return Err("Open a sketch to select its geometry".into());
                }
                self.current_mut().sketch.select_tool();
            }
            Command::Construction => {
                if !self.enabled(command) {
                    return Err("Open a sketch and apply or cancel pending edits before changing construction geometry".into());
                }
                let p = self.current_mut();
                p.sketch.toggle_construction(&mut p.session, channel)?;
            }
            Command::Dimension => {
                if self.mode != Mode::Sketch {
                    return Err("Open a sketch before dimensioning".into());
                }
                if args.len() > 2 {
                    return Err("Usage: dim [value [unit]]".into());
                }
                let value = args
                    .first()
                    .map(|v| {
                        v.parse::<f64>()
                            .map_err(|_| "Dimension must be a number".to_string())
                    })
                    .transpose()?;
                let p = self.current_mut();
                p.sketch.dimension(
                    &mut p.session,
                    value,
                    args.get(1).copied().unwrap_or("mm"),
                    channel,
                )?;
            }
            Command::FinishSketch => {
                let p = self.current_mut();
                p.sketch.close_workplane(&mut p.session, false, channel)?;
                self.mode = Mode::Model;
                self.tab = 0;
                self.resume_sheet_flange(channel, true)?;
            }
            Command::AbortSketch => {
                if self.mode != Mode::Sketch {
                    return Err("No sketch is being edited".into());
                }
                let p = self.current_mut();
                p.sketch.close_workplane(&mut p.session, true, channel)?;
                p.editor.reload(&p.session);
                p.sheet_pattern.set_authoring(false);
                self.mode = Mode::Model;
                self.tab = 0;
                self.resume_sheet_flange(channel, false)?;
            }
            Command::FinishCurve => {
                if !self.enabled(command) {
                    return Err("Place at least four spline control poles before finishing".into());
                }
                let project = self.current_mut();
                if project.sketch.can_finish_spline() {
                    project
                        .sketch
                        .finish_spline(&mut project.session, false, channel)?;
                } else {
                    // Enter ends any other drawing tool; committed geometry
                    // stays and the pending gesture is dropped (CAD-413).
                    project.sketch.end_tool();
                }
            }
            Command::SketchOperation(tool) => {
                if !self.enabled(command) {
                    return Err("Open a sketch with current valid geometry and apply or cancel pending edits first".into());
                }
                self.current_mut().sketch.begin_operation(tool)?;
                if let Some(index) = self
                    .registry
                    .workspace(Mode::Sketch)
                    .tabs
                    .iter()
                    .position(|tab| tab.tools.contains(&tool.id()))
                {
                    self.tab = index;
                }
                self.message = crate::localization::localized_format!(
                    "{} · enter sketch-plane values in the Inspector, then Preview",
                    "{} · Werte für die Skizzenebene im Inspektor eingeben und Vorschau ausführen",
                    tool.label()
                );
            }
            Command::Modeling(tool) => {
                if self.current().editor.dirty() {
                    return Err("Apply or discard parameter edits before modeling".into());
                }
                if !matches!(self.mode, Mode::Sketch | Mode::Model) {
                    return Err("Open Sketch or Model before starting a modeling tool".into());
                }
                if tool == crate::modeling::ModelingTool::Equipment && equipment_preset.is_none() {
                    if !self.current().sketch.modeling_available()
                        || !self.current().sketch.primitive_ready()
                    {
                        return Err("Apply or cancel pending edits before placing equipment".into());
                    }
                    self.current_mut().equipment_catalog = Some(Default::default());
                    return Ok(());
                }
                if tool == crate::modeling::ModelingTool::Plant && plant_preset.is_none() {
                    if !self.current().sketch.modeling_available()
                        || !self.current().sketch.primitive_ready()
                    {
                        return Err("Apply or cancel pending edits before placing plants".into());
                    }
                    self.current_mut().planting_catalog = true;
                    return Ok(());
                }
                let installed = self.library.entries.clone();
                let project = self.current_mut();
                if let Some(preset) = wood_preset {
                    project.sketch.begin_wood_preset(
                        &project.session,
                        &project.resources,
                        channel,
                        preset,
                    )?;
                } else if let Some(kind) = equipment_preset {
                    project.sketch.begin_equipment_preset(
                        &project.session,
                        &project.resources,
                        channel,
                        kind,
                    )?;
                } else if let Some(kind) = plant_preset {
                    project.sketch.begin_planting_preset(
                        &project.session,
                        &project.resources,
                        channel,
                        kind,
                    )?;
                } else {
                    project.sketch.activate_model_tool_with_args(
                        &project.session,
                        &project.resources,
                        &project.scene,
                        tool,
                        channel,
                        args,
                    )?;
                }
                if tool != crate::modeling::ModelingTool::Extrude
                    || !project.sheet_pattern.authoring()
                {
                    project.sheet_pattern.close();
                }
                if tool == crate::modeling::ModelingTool::ScrewConnection {
                    project.sketch.set_installed_symbol_library(installed);
                }
                let origin = wood_preset.map_or_else(
                    || {
                        equipment_preset
                            .map(Command::EquipmentPreset)
                            .or_else(|| plant_preset.map(Command::PlantPreset))
                            .unwrap_or(command)
                    },
                    Command::WoodPreset,
                );
                self.tab = self.workbench_tab(Mode::Model, origin);
                self.mode = Mode::Model;
                self.route_architecture_tool(tool, equipment_preset);
                self.active_tool = Some((self.active, origin));
                if self.last_model_tool != Some((self.active, origin)) {
                    self.last_model_settings = None;
                }
                self.last_model_tool = Some((self.active, origin));
                let label = wood_preset.map_or(tool.label(), |preset| preset.label());
                self.message = if matches!(
                    tool,
                    crate::modeling::ModelingTool::Box
                        | crate::modeling::ModelingTool::Cylinder
                        | crate::modeling::ModelingTool::Sphere
                ) {
                    if args.is_empty() {
                        format!("{label} · drag a viewport handle or enter dimensions")
                    } else {
                        format!(
                            "{label} · preview started. Type apply to commit or discard to cancel."
                        )
                    }
                } else if matches!(
                    tool,
                    crate::modeling::ModelingTool::Extrude | crate::modeling::ModelingTool::Revolve
                ) {
                    format!(
                        "{label} · choose profiles and edit the values in the Inspector or viewport"
                    )
                } else if self.current().sketch.topology_move_active() {
                    crate::localization::text("Drag a world axis to preview the reshaped part.")
                        .into()
                } else if matches!(
                    tool,
                    crate::modeling::ModelingTool::Move
                        | crate::modeling::ModelingTool::Copy
                        | crate::modeling::ModelingTool::Scale
                ) {
                    format!(
                        "{label} · select targets and drag a handle. Enter applies, Escape cancels."
                    )
                } else {
                    format!("{label} · choose controls in the Inspector")
                };
            }
            Command::Assembly(crate::assembly::AssemblyTool::Place) => {
                // Retained command ID shares the global Library home.
                self.invoke(Command::Extension("library"), args, channel)?;
            }
            Command::Assembly(crate::assembly::AssemblyTool::CreateAssembly) => {
                if self.current().editor.dirty() {
                    return Err(
                        "Apply or discard parameter edits before creating an assembly".into(),
                    );
                }
                if !matches!(self.mode, Mode::Sketch | Mode::Model | Mode::Motion) {
                    return Err("Open Model or Motion before creating an assembly".into());
                }
                let p = self.current_mut();
                p.sketch.begin_create_assembly(&p.session)?;
                self.tab = self.workbench_tab(Mode::Model, command);
                self.mode = Mode::Model;
                self.message =
                    "Create Assembly · review the name and parent in the Inspector".into();
            }
            Command::Assembly(tool) => {
                if self.current().editor.dirty() {
                    return Err(
                        "Apply or discard parameter edits before working with assemblies".into(),
                    );
                }
                if !matches!(self.mode, Mode::Sketch | Mode::Model | Mode::Motion) {
                    return Err("Open Model or Motion before starting an assembly tool".into());
                }
                let project = self.current_mut();
                project.sketch.begin_assembly_tool(
                    &project.session,
                    &project.resources,
                    &project.scene,
                    tool,
                    channel,
                )?;
                self.mode = if tool.motion_workspace() {
                    Mode::Motion
                } else {
                    Mode::Model
                };
                self.tab = self.workbench_tab(self.mode, command);
                self.message = crate::localization::localized_format!(
                    "{} · choose controls in the Inspector",
                    "{} · Einstellungen im Inspektor wählen",
                    crate::localization::text(tool.label())
                );
            }
            Command::Transfer => {
                if self.current().editor.dirty() {
                    return Err(
                        "Apply or discard parameter edits before transferring features".into(),
                    );
                }
                if !matches!(self.mode, Mode::Sketch | Mode::Model) {
                    return Err("Open Model before transferring features".into());
                }
                let project = self.current_mut();
                project.sketch.begin_transfer_tool(
                    &project.session,
                    &project.resources,
                    &project.scene,
                    channel,
                )?;
                self.mode = Mode::Model;
                self.tab = self.workbench_tab(Mode::Model, command);
                self.message = "Transfer features · choose source geometry and receiving faces in the Inspector".into();
            }
            Command::SheetFlange
            | Command::SheetMarks
            | Command::SheetFasteners
            | Command::SheetView => {
                if !args.is_empty() {
                    return Err("This Sheet Metal tool takes no command arguments".into());
                }
                self.invoke_sheet_action(command, channel)?;
            }
            Command::Delete => {
                if self.force_workspace_active() {
                    return Err("Delete model geometry from Model or Motion.".into());
                }
                if !args.is_empty() {
                    return Err("Delete uses the active selection and takes no arguments".into());
                }
                let mode = self.mode;
                let p = self.current_mut();
                match mode {
                    Mode::Sketch if p.sketch.editing => p.sketch.delete(&mut p.session, channel)?,
                    Mode::Model | Mode::Motion => {
                        p.sketch.delete_model_selection(&mut p.session, channel)?
                    }
                    _ => {
                        return Err(
                            "Select an editable model or sketch object in its workspace".into()
                        );
                    }
                }
            }
        }
        Ok(())
    }
    fn execute(&mut self, command: Command, args: &[&str], channel: Channel) {
        self.message_error = false;
        self.message = self
            .registry
            .tools
            .iter()
            .find(|t| t.action == command)
            .map(|t| t.label.to_string())
            .unwrap_or_default();
        if let Err(error) = self.invoke(command, args, channel) {
            if channel == Channel::Ui
                && command == Command::Preview
                && self.current().sketch.primitive_form_active()
            {
                // The dimension editor and Inspector own primitive preview feedback.
                self.message.clear();
                return;
            }
            self.message_error = true;
            self.message = error.clone();
            if matches!(
                command,
                Command::Apply | Command::Preview | Command::Parameter
            ) && !self.current().sketch.model_active()
            {
                let p = self.current_mut();
                p.editor.refresh_preview(&p.session);
            }
        }
        if channel == Channel::Ui
            && let Some(name) = self.registry.command_name(command)
        {
            self.record_command(
                std::iter::once(name)
                    .chain(args.iter().copied())
                    .collect::<Vec<_>>()
                    .join(" "),
                channel,
            );
        }
    }
    fn shared_geometry_blocks(&self, command: Command) -> bool {
        self.current().shared_geometry.is_some()
            && matches!(
                command,
                Command::Save | Command::SaveAs | Command::RecoverySnapshot
            )
    }
    fn enabled(&self, command: Command) -> bool {
        if self.shared_geometry_blocks(command) {
            return false;
        }
        if command == Command::CloseProject {
            return self.can_close_project();
        }
        let command = match command {
            Command::WoodPreset(preset) => Command::Modeling(preset.tool()),
            Command::EquipmentPreset(_) => {
                Command::Modeling(crate::modeling::ModelingTool::Equipment)
            }
            Command::PlantPreset(_) => Command::Modeling(crate::modeling::ModelingTool::Plant),
            Command::ArchitectureCategory(_) => return !self.welcome && self.mode == Mode::Model,
            Command::ArchitectureParent => {
                return !self.welcome
                    && self.mode == Mode::Model
                    && self.current().architecture_category.is_some();
            }
            Command::BooleanOperation(_) => {
                Command::Modeling(crate::modeling::ModelingTool::Boolean)
            }
            other => other,
        };
        if self.welcome
            && !matches!(
                command,
                Command::New
                    | Command::NewWindow
                    | Command::Open
                    | Command::RecoverProjects
                    | Command::Examples
                    | Command::KeyboardShortcuts
            )
        {
            return false;
        }
        if self.measurement_blocks(command) {
            return false;
        }
        if self.export_blocks(command) {
            return false;
        }
        if self.drawing_blocks(command) {
            return false;
        }
        if let Some(editor) = &self.current().sketch.generator {
            let p = self.current();
            match command {
                Command::Apply => return editor.can_apply(&p.session, &p.resources),
                Command::Preview => return !editor.pending(),
                Command::Discard => return true,
                Command::Mode(mode) => return mode == Mode::Model,
                _ => {}
            }
        }
        let pending = || self.current().pending_edits();
        let pending_before_metadata_commit = || {
            if self.mode == Mode::Parameters && self.tab == 0 {
                self.current().pending_non_metadata_edits()
            } else {
                pending()
            }
        };
        match command {
            Command::Mode(Mode::Render) => {
                self.mode == Mode::Render
                    || self.current().studio.pending()
                    || !pending_before_metadata_commit()
                    || self.only_parameter_rows_pending()
            }
            Command::Mode(Mode::Export) => {
                self.mode == Mode::Export
                    || !pending_before_metadata_commit()
                    || self.only_parameter_rows_pending()
            }
            Command::External(_) => {
                self.mode == Mode::Sketch
                    && !self.current().editor.dirty()
                    && self
                        .current()
                        .sketch
                        .external_ready(&self.current().session)
            }
            Command::Apply if self.current().sketch.external_pending() => self
                .current()
                .sketch
                .external_can_apply(&self.current().session),
            Command::Discard
                if self.current().sketch.external_pending()
                    || self.current().sketch.external_active() =>
            {
                true
            }
            Command::Preview if self.current().sketch.external_active() => self
                .current()
                .sketch
                .external_can_preview(&self.current().session),
            Command::Extension("print-plate") => {
                !self.current().pending_edits() && !self.file_busy()
            }
            Command::Export(tool) => {
                (!self.current().plate_active
                    || matches!(
                        tool,
                        crate::exchange::ExportTool::NewSet
                            | crate::exchange::ExportTool::SheetStep
                            | crate::exchange::ExportTool::ScheduleCsv
                    ))
                    && self.export_controls_clear()
                    && self
                        .current()
                        .exchange
                        .enabled(tool, &self.current().session)
                    && (self.export_io_allowed()
                        || !matches!(
                            tool,
                            crate::exchange::ExportTool::Run | crate::exchange::ExportTool::Preview
                        ))
            }
            Command::Print(tool) => {
                !self.current().editor.dirty()
                    && !self.current().sketch.has_pending_edits()
                    && !self.current().drawings.dirty()
                    && !self.current().exchange.dirty()
                    && !self.current().plate.dirty()
                    && self.current().print.enabled(tool, &self.current().session)
                    && (tool == crate::print::PrintTool::Cancel
                        || (self.export_io_allowed() && self.file_action.is_none()))
            }
            Command::Apply | Command::Discard if self.mode == Mode::Export => {
                self.current().exchange.dirty() || self.current().plate.dirty()
            }
            Command::Apply if self.current().sketch.model_active() => self
                .current()
                .sketch
                .model_can_apply(&self.current().session, &self.current().resources),
            Command::Preview if self.current().sketch.model_active() => {
                let p = self.current();
                p.sketch.model_can_preview(&p.session, &p.resources)
            }
            Command::Discard if self.current().sketch.model_active() => true,
            Command::Discard if self.current().sketch.awaiting_model_targets() => true,
            Command::Drawing(tool) => {
                !self.current().editor.dirty()
                    && !self.current().sketch.has_pending_edits()
                    && self
                        .current()
                        .drawings
                        .enabled(tool, &self.current().session)
            }
            Command::Apply | Command::Discard if self.mode == Mode::Drawings => {
                self.current().drawings.dirty()
            }
            Command::Apply if self.current().sketch.material_library().dirty() => self
                .current()
                .sketch
                .material_library()
                .can_confirm(&self.current().session),
            Command::Discard
                if self.current().sketch.hierarchy_tool_active()
                    || self.current().sketch.symbol_library_active() =>
            {
                true
            }
            Command::Discard if self.current().sketch.material_library().dirty() => true,
            Command::Preview if self.current().sketch.material_library().dirty() => self
                .current()
                .sketch
                .material_library()
                .can_preview(&self.current().session),
            Command::Mode(_) | Command::Parameter
                if self.current().sketch.material_library().dirty() =>
            {
                false
            }
            Command::Apply | Command::Discard
                if self.current().sketch.image_active()
                    || self.current().sketch.spatial_active() =>
            {
                true
            }
            Command::Apply => self.current().editor.can_apply(&self.current().session),
            Command::Discard | Command::Preview => self.current().editor.dirty(),
            Command::SheetFlange
            | Command::SheetMarks
            | Command::SheetFasteners
            | Command::SheetView => self.sheet_action_ready(command).is_ok(),
            Command::Modeling(_) => {
                matches!(self.mode, Mode::Sketch | Mode::Model)
                    && !self.current().editor.dirty()
                    && self.current().sketch.modeling_available()
            }
            Command::Assembly(_) => {
                matches!(self.mode, Mode::Sketch | Mode::Model | Mode::Motion)
                    && !self.current().editor.dirty()
                    && self.current().sketch.modeling_available()
            }
            Command::Transfer => {
                matches!(self.mode, Mode::Sketch | Mode::Model)
                    && !self.current().editor.dirty()
                    && self.current().sketch.has_transfer_backend()
                    && self.current().sketch.modeling_available()
            }
            Command::Mode(mode)
                if self.current().sketch.model_interaction_active()
                    || self.current().sketch.hierarchy_tool_active() =>
            {
                matches!(mode, Mode::Model | Mode::Motion)
            }
            Command::Parameter
                if self.current().sketch.model_interaction_active()
                    || self.current().sketch.hierarchy_tool_active() =>
            {
                false
            }
            Command::Undo => self.current().session.can_undo() && !pending(),
            Command::Redo => self.current().session.can_redo() && !pending(),
            Command::Save | Command::SaveAs => {
                !pending_before_metadata_commit() && !self.file_busy()
            }
            Command::ExportViewportPng => self.viewport_png_available(),
            Command::RecoverySnapshot => !pending() && !self.file_busy(),
            Command::Open | Command::ImportSource | Command::RecoverProjects => !self.file_busy(),
            Command::Extension("script-generator") => {
                !pending()
                    && !self.current().sketch.editing
                    && !self.current().sketch.picking
                    && !self.current().sketch.model_active()
                    && !self.file_busy()
                    && self.model_backends.is_some()
            }
            Command::NewSketch | Command::Extension("sketch-3d") => {
                !pending() && !self.current().sketch.editing && !self.file_busy()
            }
            Command::Import => !pending() && !self.file_busy() && self.file_action.is_none(),
            Command::Engraving => !pending() && !self.current().sketch.editing,
            Command::AbortSketch => {
                self.mode == Mode::Sketch
                    && (self.current().sketch.editing || self.current().sketch.picking)
            }
            Command::ImportArtwork => !pending() && !self.file_busy(),
            Command::Extension("place-from-file" | "reference-image") => {
                !pending()
                    && !self.file_busy()
                    && self.file_action.is_none()
                    && self.current().sketch.mesh_placement_ready()
            }
            Command::Extension("place-project" | "include-file") => {
                self.project_reference_picker_ready()
            }
            Command::FinishCurve => {
                let sketch = &self.current().sketch;
                self.mode == Mode::Sketch
                    && !pending()
                    && (sketch.can_finish_spline() || sketch.editing && sketch.tool.is_some())
            }
            Command::SketchOperation(_) => {
                self.mode == Mode::Sketch && !pending() && self.current().sketch.operation_ready()
            }
            Command::SketchSelect => self.mode == Mode::Sketch && self.current().sketch.editing,
            Command::Draw(_)
            | Command::Construction
            | Command::Dimension
            | Command::FinishSketch => {
                self.mode == Mode::Sketch && self.current().sketch.editing && !pending()
            }
            Command::Delete => {
                !pending()
                    && !self.force_workspace_active()
                    && (matches!(self.mode, Mode::Model | Mode::Motion)
                        || (self.mode == Mode::Sketch && self.current().sketch.editing))
            }
            Command::Extension("duplicate") => {
                let project = self.current();
                self.mode == Mode::Model
                    && !pending()
                    && project
                        .sketch
                        .duplicate_ready(&project.session, &project.scene)
            }
            Command::Extension("materials") => !pending(),
            Command::Extension(id) if crate::materials::is_new_definition(id) => {
                self.mode == Mode::Parameters
                    && self.tab == project::MATERIALS_TAB
                    && !self.current().editor.dirty()
                    && !self.current().sketch.material_library().dirty()
            }
            Command::Extension("drawing-pdf") => self.drawing_pdf_entry().is_ok(),
            Command::Extension("cut-list") => self.panel_cut_list_entry().is_ok(),
            Command::Extension(id @ ("appearance" | "render-view" | "blender")) => {
                self.render_command_enabled(id)
            }
            Command::Extension("symbol" | "library" | "place-hardware") => {
                !pending() && self.current().sketch.has_symbol_backend()
            }
            Command::Extension(
                id @ (mechanical_imports::IMPORT_STEP
                | mechanical_imports::IMPORT_KICAD
                | mechanical_imports::IMPORT_UPDATE),
            ) => self.mechanical_import_enabled(id),
            Command::Extension("ground") => self.mode == Mode::Model && !pending(),
            Command::Extension("settings") => true,
            Command::Extension(id) if studio::Panel::from_action(id).is_some() => {
                self.mode == Mode::Render
            }
            Command::Extension(id) if crate::registry::force_tool(id) => {
                self.force_workspace_active() && self.current().simulation.enabled(id)
            }
            Command::Extension(_) => false,
            _ => true,
        }
    }
    #[cfg(test)]
    fn example(&mut self) -> Result<(), String> {
        let mut project =
            Project::new(Document::new("Cabinet parameters").map_err(|e| e.to_string())?)?;
        let mut edits = Vec::new();
        for (name, expression, description) in [
            ("width", "600", "Overall cabinet width"),
            ("stock", "18", "Material thickness"),
            ("rail_gap", "12.5", "Drawer rail clearance"),
            (
                "drawer_width",
                "=$width - 2 * $stock - $rail_gap",
                "Derived drawer width",
            ),
        ] {
            let mut e = Entity::new(
                name,
                EntityData::Parameter {
                    expression: expression.into(),
                    unit: "mm".into(),
                    exposed: name != "drawer_width",
                    inputs: vec![],
                },
            );
            e.description = description.into();
            edits.push(Mutation::Insert(e));
        }
        project
            .session
            .apply(Request {
                expected_revision: 0,
                actor: Actor::local(Channel::Ui),
                label: "Create cabinet parameter example".into(),
                edits,
            })
            .map_err(|e| e.to_string())?;
        project.editor.reload(&project.session);
        self.leave_project_status();
        self.projects.push(project);
        self.active = self.projects.len() - 1;
        self.mode = Mode::Parameters;
        self.tab = 0;
        Ok(())
    }
    fn header(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        let mut recent = None;
        let mut switch = None;
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 36.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                if cfg!(target_os = "macos") {
                    ui.add_space(74.0);
                }
                let title_drag = if cfg!(target_os = "macos") {
                    egui::Sense::drag()
                } else {
                    egui::Sense::hover()
                };
                let brand = ui.heading(crate::localization::text("ToskCAD")).interact(title_drag);
                if brand.drag_started() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                ui.add_space(12.0);
                let file = ui.add(egui::Button::new(crate::localization::text("File")).frame(false).min_size(egui::vec2(32., 26.)));
                context_help::menu(&file);
                    egui::Popup::menu(&file).show(|ui| {
                    let groups: &[&[(&str, Command)]] = &[
                        &[("New Document", Command::New), ("New Window", Command::NewWindow)],
                        &[("Open project or DXF…", Command::Open), ("Examples…", Command::Examples), ("Recover Projects…", Command::RecoverProjects)],
                        &[("Save Project", Command::Save), ("Save Project As…", Command::SaveAs), ("Close Project", Command::CloseProject)],
                        &[("Export viewport PNG…", Command::ExportViewportPng), ("Import…", Command::Import), ("Create recovery snapshot", Command::RecoverySnapshot)],
                    ];
                    for (index, group) in groups.iter().enumerate() {
                        if index > 0 {
                            ui.separator();
                        }
                        for &(label, command) in *group {
                            let label = crate::localization::text(label);
                            if ui.add_enabled(self.enabled(command), egui::Button::new(label))
                                .on_hover_text(self.command_help(command, label, ui.ctx())).clicked() {
                                action = Some(command);
                                ui.close();
                            }
                            if command == Command::Open {
                                ui.menu_button(crate::localization::text("Recent Projects"), |ui| {
                                    if self.recents.is_empty() {
                                        ui.label(crate::localization::text("No recent projects"));
                                    }
                                    egui::ScrollArea::vertical().max_height(250.).show(ui, |ui| {
                                        for item in &self.recents {
                                            if ui.add_enabled(self.enabled(Command::Open), egui::Button::new(&item.title))
                                                .on_hover_text(item.path.display().to_string()).clicked()
                                            {
                                                recent = Some(item.path.clone());
                                                egui::Popup::close_all(ui.ctx());
                                            }
                                        }
                                    });
                                });
                            }
                        }
                    }
                });
                switch = self.project_switcher(ui);
                for (icon, label, command) in [
                    (Icon::Save, "Save", Command::Save),
                    (Icon::Undo, "Undo", Command::Undo),
                    (Icon::Redo, "Redo", Command::Redo),
                ] {
                    let label = crate::localization::text(label);
                    let enabled = self.enabled(command);
                    if ui
                        .add_enabled_ui(enabled, |ui| {
                            icons::compact_button(
                                ui,
                                icon,
                                &self.command_help(command, label, ui.ctx()),
                            )
                        })
                        .inner
                        .clicked()
                    {
                        action = Some(command);
                    }
                }
                let width = Mode::ALL
                    .iter()
                    .map(|m| {
                        ui.painter()
                            .layout_no_wrap(
                                m.display_title().into(),
                                egui::FontId::proportional(12.0),
                                Color32::WHITE,
                            )
                            .size()
                            .x
                            .ceil()
                            + 24.0
                    })
                    .sum::<f32>()
                    + ui.spacing().item_spacing.x * (Mode::ALL.len()+2) as f32
                    + 52.;
                let search_width = (ui.available_width() - width - 30.).clamp(100., 220.);
                let ideal = ui.ctx().content_rect().center().x - search_width * 0.5;
                let left_gap = (ideal - ui.cursor().left() - ui.spacing().item_spacing.x)
                    .max(0.)
                    .min((ui.available_width() - width - search_width - 16.).max(0.));
                let (_, left_drag) =
                    ui.allocate_exact_size(egui::vec2(left_gap, 30.), title_drag);
                if left_drag.drag_started() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                let search_id = ui.id().with("tool-finder-input");
                let mut find_step = 0;
                let mut find_submit = false;
                if ui.is_enabled() && self.find_open && ui.memory(|memory| memory.has_focus(search_id)) {
                    ui.input_mut(|input| {
                        if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {find_step = 1;}
                        if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {find_step = -1;}
                        find_submit = input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                    });
                }
                let search = ui.add_sized(
                    [search_width, 28.],
                    egui::TextEdit::singleline(&mut self.find)
                        .id(search_id)
                        .hint_text(crate::localization::text("Find a tool…"))
                        .horizontal_align(egui::Align::Center)
                        .vertical_align(egui::Align::Center)
                        .margin(egui::Margin::symmetric(24, 4)),
                );
                icons::paint_sized(
                    ui,
                    Icon::Hammer,
                    egui::pos2(search.rect.left() + 13., search.rect.center().y),
                    Color32::from_rgb(170, 190, 214),
                    16.,
                );
                if self.focus_search {
                    search.request_focus();
                    self.focus_search = false;
                    self.find_open = true;
                }
                if search.changed() || search.gained_focus() || search.clicked() {
                    self.find_open = true;
                }
                if search.changed() {self.find_index = 0;}
                let results: Vec<_> = if self.find_open {
                    self.registry.search(&self.find).into_iter()
                        .filter(|tool| self.mode != Mode::Model || tool.action != Command::Preview)
                        .copied().collect()
                } else {Vec::new()};
                let no_matches=results.is_empty();
                let available: Vec<_> = results.iter().filter(|tool|self.enabled(tool.action)).collect();
                self.find_index = self.find_index.min(available.len().saturating_sub(1));
                if !available.is_empty() {
                    if find_step > 0 {self.find_index=(self.find_index+1)%available.len();}
                    else if find_step < 0 {self.find_index=(self.find_index+available.len()-1)%available.len();}
                    if find_submit {action=Some(available[self.find_index].action);}
                }
                search
                    .clone()
                    .on_hover_text(crate::localization::text("Find tools by name or command alias · Cmd/Ctrl+F · Up/Down to choose · Enter to run · Escape to close"));
                let mut open = self.find_open;
                egui::Popup::from_response(&search)
                    .open_bool(&mut open)
                    .align(egui::RectAlign::BOTTOM_START)
                    .width(search_width.max(260.))
                    .show(|ui| {
                        ui.set_min_width(search_width.max(260.) - 16.);
                        egui::ScrollArea::vertical()
                            .max_height(300.)
                            .show(ui, |ui| {
                                let mut index = 0;
                                for tool in results {
                                    let enabled = self.enabled(tool.action);
                                    let selected = enabled && self.find_index == index;
                                    if enabled {index+=1;}
                                    // Where the tool lives and, for a format
                                    // search, what it writes (CAD-157).
                                    let place = self.registry.location(tool.action).map(|(mode, tab)| format!("{} › {}", mode.display_title(), crate::localization::text(tab))).unwrap_or_default();
                                    let note = crate::tool_search::note(&self.find, tool.id).map(|note| format!("\n{}", crate::localization::text(&note))).unwrap_or_default();
                                    let help = self.command_help(tool.action, tool.display_label(), ui.ctx());
                                    let has_disabled_help = !enabled && matches!(tool.action, Command::Extension("drawing-pdf") | Command::Drawing(crate::drawings::DrawingTool::Detail));
                                    let disabled_help = if has_disabled_help { help.as_str() } else { crate::localization::text("Unavailable in this context") };
                                    let response = ui
                                        .add_enabled(
                                            enabled,
                                            egui::Button::new(tool.display_label()).shortcut_text(place.as_str()).selected(selected),
                                        )
                                        .on_disabled_hover_text(format!("{disabled_help}{note}"))
                                        .on_hover_text(format!("{help}{note}"));
                                    if has_disabled_help {
                                        ui.ctx().accesskit_node_builder(response.id, |node| node.set_description(help.as_str()));
                                    }
                                    if selected && find_step != 0 {response.scroll_to_me(Some(egui::Align::Center));}
                                    if response.clicked() {
                                        action = Some(tool.action);
                                    }
                                }
                                if index == 0 {
                                    if no_matches {
                                    ui.label(crate::localization::text("No matching tools"));
                                    } else {ui.label(crate::localization::text("Matching tools are unavailable in this context"));}
                                }
                            });
                    });
                if action.is_some() {
                    open = false;
                    search.surrender_focus();
                }
                self.find_open = open;
                let (_, drag) = ui.allocate_exact_size(
                    egui::vec2((ui.available_width() - width).max(0.0), 30.0),
                    title_drag,
                );
                if drag.drag_started() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let settings = icons::compact_button(ui, Icon::Settings, crate::localization::text("Settings"));
                    context_help::menu(&settings);
                    egui::Popup::menu(&settings).show(|ui| {
                        if ui.button(crate::localization::text("Preferences…")).clicked() {
                            action = Some(Command::Extension("settings"));
                            ui.close();
                        }
                        if ui.button(crate::localization::text("Projects listed in Library…")).clicked() {
                            self.library_management_open = true;
                            ui.close();
                        }
                        if ui.button(crate::localization::text("Keyboard Shortcuts")).clicked() {
                            action = Some(Command::KeyboardShortcuts);
                            ui.close();
                        }
                        let pending = self.current().control.pending().len();
                        let history = if pending == 0 { "MCP History".into() } else { format!("MCP History ({pending})") };
                        if ui.button(history).clicked() {
                            self.history_open = true;
                            ui.close();
                        }
                        ui.separator();
                        self.current_mut().sketch.panel_controls(ui);
                    });
                    context_help::button(ui);
                    // The user menu returns with server functionality (signed-in
                    // users, shared projects). Until then every transaction is the
                    // local user, so the title bar shows no user button.
                    // let user=icons::compact_button(ui,Icon::User,crate::localization::text("Local user · session and controls"));
                    // egui::Popup::menu(&user).show(|ui| {
                    //     ui.strong(crate::localization::text("Local session"));
                    //     ui.label(crate::localization::text("Actor: local-user"));
                    //     ui.small(crate::localization::text("Document transactions record their actor and control channel."));
                    // });
                    for mode in Mode::ALL.into_iter().rev() {
                        let color = mode.color().gamma_multiply(1.6);
                        let mut tab = controls::tab(
                            ui,
                            mode.display_title(),
                            self.mode.top_level() == mode,
                            TabColors {
                                text: color,
                                background: Color32::TRANSPARENT,
                                active_text: color,
                                active_background: Color32::from_rgb(37, 45, 56),
                            },
                        );
                        if mode == Mode::Parameters && self.project_tab_pending() {
                            self.paint_project_pending_marker(ui, &tab);
                            tab = tab.on_hover_text(
                                crate::localization::text("Unapplied parameter edits · Apply and Rebuild or Discard Edit"),
                            );
                        }
                        if tab.clicked() {
                            action = Some(Command::Mode(mode));
                        }
                    }
                });
            },
        );
        if let Some(index) = switch
            && !self.guard_parameter_leave(parameter_leave::ParameterLeave::Project(index))
        {
            self.activate_project(index);
        }
        if let Some(path) = recent
            && let Err(error) = self.load_path(path)
        {
            self.message = error;
            self.message_error = true;
        }
        if let Some(action) = action {
            self.execute(action, &[], Channel::Ui);
            ui.ctx().request_repaint();
        }
    }
    fn effective_ribbon_tab(&self) -> usize {
        let tabs = &self.registry.workspace(self.mode).tabs;
        let tab = self.tab.min(tabs.len() - 1);
        if tabs[tab].requires_active_sketch && !self.current().sketch.editing {
            0
        } else {
            tab
        }
    }
    fn force_workspace_active(&self) -> bool {
        self.mode == Mode::Motion
            && self.registry.workspace(Mode::Motion).tabs[self.effective_ribbon_tab()].title
                == crate::registry::FORCES_TAB
    }
    fn workspace_tab_bar(&self, ui: &mut egui::Ui) -> (Option<usize>, Option<Command>) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let project = self.mode.top_level() == Mode::Parameters;
        let visible_mode = if project { Mode::Parameters } else { self.mode };
        let workspace = self.registry.workspace(visible_mode);
        let selected = if project {
            self.project_tab_index()
        } else {
            self.tab
        };
        let category = self.active_architecture_category();
        let tabs = if category.is_some() {
            Vec::new()
        } else if project {
            (0..workspace.tabs.len())
                .map(|index| (index, false))
                .collect()
        } else {
            self.ribbon_tabs()
        };
        let accent = visible_mode.color();
        let colors = TabColors {
            text: Color32::WHITE,
            background: accent,
            active_text: accent,
            active_background: Color32::WHITE,
        };
        let architecture = self.mode == Mode::Model
            && workspace
                .tabs
                .get(self.tab)
                .is_some_and(|tab| tab.title == "Architecture");
        egui::Frame::new()
            .fill(accent)
            .inner_margin(egui::Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let opacity = ui.opacity();
                    if architecture {
                        let id = ui.make_persistent_id((
                            "architecture-tab-transition",
                            self.current().local_id,
                        ));
                        let nested = ui
                            .ctx()
                            .animate_bool_with_time(id, category.is_some(), 0.18);
                        let incoming = if category.is_some() {
                            nested
                        } else {
                            1. - nested
                        };
                        ui.multiply_opacity(0.45 + 0.55 * incoming);
                    }
                    let category_action = category
                        .and_then(|category| self.architecture_category_tabs(ui, category, colors));
                    let mut selected_tab = None;
                    for (index, hidden) in tabs {
                        let tab = &workspace.tabs[index];
                        let button = |ui: &mut egui::Ui| {
                            controls::tab_with_icon(
                                ui,
                                crate::ribbon_ui::workspace_tab_icon(visible_mode, tab.title),
                                tab.display_title(),
                                selected == index,
                                colors,
                            )
                        };
                        let response = if project && self.project_tab_blocked(index) {
                            ui.add_enabled_ui(false, button)
                                .inner
                                .on_disabled_hover_text(crate::localization::text(
                                    "Apply or discard the current draft first",
                                ))
                        } else {
                            button(ui)
                        };
                        let response = if hidden {
                            response.on_hover_text(crate::localization::text(
                                "Hidden in Settings · shown while this workbench is in use",
                            ))
                        } else {
                            response
                        };
                        if response.clicked() {
                            selected_tab = Some(index);
                        }
                    }
                    ui.set_opacity(opacity);
                    let action = if matches!(
                        visible_mode,
                        Mode::Model | Mode::Sketch | Mode::Motion | Mode::Drawings
                    ) {
                        self.utility_actions(ui)
                    } else {
                        None
                    };
                    (selected_tab, category_action.or(action))
                })
                .inner
            })
            .inner
    }
    fn choosing_sketch_plane(&self) -> bool {
        self.mode == Mode::Sketch && self.tab == 0 && self.current().sketch.picking
    }

    fn sketch_plane_ribbon(&mut self, ui: &mut egui::Ui) {
        use crate::{
            icons::{self, Icon},
            localization::text,
        };
        use multicad_core::sketch::Datum;
        ui.horizontal(|ui| {
            for (datum, label) in [(Datum::Xy, "XY"), (Datum::Yz, "YZ"), (Datum::Xz, "ZX")] {
                let hint = crate::localization::localized_format!(
                    "Sketch on the {label} plane",
                    "Skizze auf der {label}-Ebene"
                );
                if icons::tool_with_hint(ui, Icon::SketchPlane(datum), label, &hint).clicked() {
                    self.execute(Command::NewSketch, &[datum.label()], Channel::Ui);
                }
            }
            ui.separator();
            if icons::tool_with_hint(ui, Icon::Wire, "3D", text("3D Sketch")).clicked() {
                self.execute(Command::Extension("sketch-3d"), &[], Channel::Ui);
            }
            if icons::tool_with_hint(
                ui,
                Icon::Sketch,
                text("Custom"),
                text("Select a plane in the viewer, or choose one below."),
            )
            .clicked()
            {
                self.current_mut().sketch.show_custom_plane();
            }
        });
    }

    fn ribbon(&mut self, ui: &mut egui::Ui) {
        let workspace = self.registry.workspace(self.mode).clone();
        self.tab = self.effective_ribbon_tab();
        let (selected_tab, mut action) = self.workspace_tab_bar(ui);
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        if workspace.tabs[self.tab].uses_tool_strip(self.mode) {
            egui::Frame::new()
                .fill(Color32::BLACK)
                .inner_margin(egui::Margin {
                    left: crate::theme::GUTTER,
                    right: crate::theme::GUTTER,
                    top: 0,
                    bottom: RIBBON_BOTTOM_PAD as i8,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if self.choosing_sketch_plane() {
                        self.sketch_plane_ribbon(ui);
                        return;
                    }
                    if self.mode == Mode::Model && self.current().sketch.spatial_active() {
                        let sketch = &self.current().sketch;
                        let chosen = crate::ribbon_ui::show_selectable(
                            ui,
                            &self.registry,
                            Mode::Sketch,
                            &self.registry.workspace(Mode::Sketch).tabs[0],
                            true,
                            |command| match command {
                                Command::FinishSketch => sketch.spatial_ready(),
                                Command::Dimension | Command::Delete => false,
                                _ => true,
                            },
                            |_, label| label.to_owned(),
                            |_| false,
                        );
                        if let Some(command) = chosen {
                            action = Some(match command {
                                Command::FinishSketch => Command::Apply,
                                Command::AbortSketch => Command::Discard,
                                other => other,
                            });
                        }
                        return;
                    }
                    let category = self.active_architecture_category();
                    let context = ui.ctx().clone();
                    let sketch = &self.current().sketch;
                    let tool_active = |command| self.tool_active(command);
                    let forces = self
                        .force_workspace_active()
                        .then(|| self.current().simulation.ribbon(&self.registry));
                    let chosen = crate::ribbon_ui::show_selectable_with_category(
                        ui,
                        forces.as_ref().unwrap_or(&self.registry),
                        self.mode,
                        &workspace.tabs[self.tab],
                        sketch.editing,
                        |command| self.enabled(command),
                        |command, label| self.command_help(command, label, &context),
                        |command| match command {
                            Command::Draw(tool) => sketch.editing && sketch.tool == Some(tool),
                            Command::Construction => sketch.editing && sketch.construction(),
                            Command::SketchSelect => sketch.select_active(),
                            command => tool_active(command),
                        },
                        category,
                    );
                    if chosen.is_some() {
                        action = chosen;
                    }
                });
        }
        if let Some(index) = selected_tab {
            if self.mode == Mode::Motion
                && workspace.tabs[index].title == crate::registry::FORCES_TAB
            {
                if self.current().sketch.has_pending_edits() {
                    self.message = crate::localization::text(
                        "Finish the current Motion edits before opening Forces.",
                    )
                    .into();
                    self.message_error = true;
                    return;
                }
                self.current_mut().sketch.close_saved_motion();
            }
            // Lay out the old band's tools until the next frame sizes the panel
            // for the newly selected workbench.
            self.tab = index;
            self.current_mut().view_restore_pending = false;
            ui.ctx().request_repaint();
        }
        if let Some(action) = action {
            self.execute(action, &[], Channel::Ui);
            ui.ctx().request_repaint();
        }
    }
    fn submit_line(&mut self, line: String) {
        match self.registry.parse_line(&line) {
            Ok((command, args)) => self.execute(command, &args, Channel::CommandLine),
            Err(error) => {
                self.message = error;
                self.message_error = true;
            }
        }
        self.record_command(line, Channel::CommandLine);
    }
    fn record_command(&mut self, input: String, channel: Channel) {
        self.command_log.push_back(CommandRecord {
            input,
            result: self.message.clone(),
            error: self.message_error,
            channel,
        });
        if self.command_log.len() > 100 {
            self.command_log.pop_front();
        }
    }
    fn command_completion(&self) -> Option<&'static str> {
        let workbench = self
            .registry
            .workspace(self.mode)
            .tabs
            .get(self.tab)
            .map(|tab| tab.title);
        self.registry.complete(&self.command, |command| {
            self.enabled(command)
                .then(|| match self.registry.location(command) {
                    Some((mode, tab)) if mode == self.mode && Some(tab) == workbench => 0,
                    Some((mode, _)) if mode == self.mode => 1,
                    None => 2,
                    _ => 3,
                })
        })
    }
    fn command_line(&mut self, ui: &mut egui::Ui) {
        if self.command_history_open {
            ui.strong(crate::localization::text("Command history"));
            egui::ScrollArea::vertical()
                .max_height(190.)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for record in &self.command_log {
                        ui.monospace(format!("> {}", record.input));
                        ui.colored_label(
                            if record.error {
                                Color32::LIGHT_RED
                            } else {
                                Color32::GRAY
                            },
                            crate::localization::text(&record.result),
                        );
                    }
                    ui.separator();
                    ui.small(crate::localization::text("Document transactions"));
                    for entry in self.current().session.activity() {
                        ui.small(format!(
                            "r{} · {:?} · {}",
                            entry.change.revision, entry.actor.channel, entry.label
                        ));
                    }
                });
            ui.separator();
        }
        ui.horizontal(|ui| {
            if controls::history_prompt(ui, self.command_history_open).clicked() {
                self.command_history_open = !self.command_history_open;
            }
            let width = (ui.available_width() - 18.).max(0.);
            let status_width = (width * 0.43).min(560.);
            let output = egui::TextEdit::singleline(&mut self.command)
                .hint_text(crate::localization::text("Command…"))
                .vertical_align(egui::Align::Center)
                .background_color(Color32::BLACK)
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(4))
                .font(egui::TextStyle::Monospace)
                .min_size(egui::vec2(width, 28.))
                .desired_width((width - 8.).max(0.))
                .show(ui);
            let response = &output.response.response;
            if self.focus_command {
                response.request_focus();
                self.focus_command = false;
            }
            let cursor = output.cursor_range.filter(|cursor| {
                response.has_focus()
                    && cursor.is_empty()
                    && cursor.primary.index == output.galley.end().index
            });
            let completion = cursor.and_then(|_| self.command_completion());
            let accepted = completion.filter(|_| {
                ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Tab))
            });
            // egui resolves focus traversal at the start of the next pass.
            // Decide Tab ownership from the cursor and input after editing.
            if response.has_focus() {
                ui.memory_mut(|memory| {
                    memory.set_focus_lock_filter(
                        response.id,
                        egui::EventFilter {
                            tab: completion.is_some() && accepted.is_none(),
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            ..Default::default()
                        },
                    )
                });
            }
            if let Some(name) = accepted {
                self.command = name.to_owned();
                let mut state = output.state;
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::one(
                        egui::text::CCursor::new(name.chars().count()),
                    )));
                state.store(ui.ctx(), response.id);
                ui.ctx().request_repaint();
            }
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            let mut shown_width = output.galley.size().x;
            if accepted.is_none()
                && let (Some(cursor), Some(name)) = (cursor, completion)
            {
                let caret = output.galley.pos_from_cursor(cursor.primary);
                let position =
                    output.galley_pos + (caret.left_top() - output.galley.rect.left_top());
                let muted = Color32::from_gray(128);
                let suffix =
                    ui.painter()
                        .layout_no_wrap(name[self.command.len()..].to_owned(), font, muted);
                shown_width += suffix.size().x;
                ui.painter().with_clip_rect(output.text_clip_rect).galley(
                    position + egui::vec2(1., 0.),
                    suffix,
                    muted,
                );
            }
            let message = displayed_status(&self.message);
            response.clone().on_hover_text(format!(
                "{}\n{message}",
                crate::localization::text(
                    "Enter a command: params, param, start, rect, apply, undo, save"
                )
            ));
            let status = match self
                .command_log
                .back()
                .filter(|record| record.channel == Channel::Ui)
            {
                Some(record) => format!(
                    "> {} · {message} · r{}",
                    record.input,
                    self.current().session.revision()
                ),
                None => format!("{message} · r{}", self.current().session.revision()),
            };
            // Status is paint over one continuous input, never a second column.
            // Long focused commands can use the whole input without obstruction.
            if shown_width < width - status_width - 20. {
                let mut job = egui::text::LayoutJob::simple(
                    status.clone(),
                    egui::FontId::proportional(11.),
                    if self.message_error {
                        Color32::LIGHT_RED
                    } else {
                        Color32::GRAY
                    },
                    (status_width - 8.).max(0.),
                );
                job.wrap.max_rows = 1;
                let galley = ui.painter().layout_job(job);
                let clip = egui::Rect::from_min_max(
                    egui::pos2(response.rect.right() - status_width, response.rect.top()),
                    response.rect.right_bottom(),
                );
                let status_response =
                    ui.interact(clip, ui.id().with("command-status"), egui::Sense::hover());
                status_response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &status)
                });
                status_response.on_hover_text(status);
                ui.painter().with_clip_rect(clip).galley(
                    egui::pos2(
                        response.rect.right() - galley.size().x - 4.,
                        response.rect.center().y - galley.size().y / 2.,
                    ),
                    galley,
                    Color32::WHITE,
                );
            }
            if ui.is_enabled()
                && response.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
            {
                let line = std::mem::take(&mut self.command);
                self.submit_line(line);
                response.request_focus();
            }
        });
    }
    fn shortcut_context(&self, ctx: &egui::Context) -> shortcuts::Context<'static> {
        let workspace = self.registry.workspace(self.mode);
        shortcuts::Context {
            mode: self.mode,
            workspace: workspace.tabs[self.tab.min(workspace.tabs.len() - 1)].title,
            sketch_editing: self.current().sketch.editing,
            viewport: self.mode.top_level() != Mode::Parameters,
            text_input: ctx.text_edit_focused(),
            blocked: self.file_action.is_some()
                || self.startup_update.modal_visible()
                || self.recovery_open
                || self.replacement.is_some()
                || self.find_open
                || self.close_confirm
                || self.close_project_confirm.is_some()
                || self.parameter_leave.is_some()
                || self.history_open
                || self.import_open
                || self.settings_open
                || self.library_management_open
                || self.render_preview.is_some()
                || self.current().sketch.symbol_library_active()
                || self.current().sketch.model_deletion_pending()
                || self.current().equipment_catalog.is_some()
                || self.current().planting_catalog
                || self.shortcut_help
                || self.current().exchange.drawing_pdf_open()
                || self.current().exchange.panel_cut_list_open()
                || self.drawing_title_edit_open()
                || crate::modeling::exact_gizmo_entry_open(ctx)
                || egui::Popup::is_any_open(ctx),
        }
    }
    fn command_help(&self, command: Command, label: &str, ctx: &egui::Context) -> String {
        if let Command::Extension(id) = command
            && crate::registry::force_tool(id)
        {
            return self.current().simulation.hint(id).into();
        }
        if command == Command::Drawing(crate::drawings::DrawingTool::Detail) {
            if self.current().editor.dirty() || self.current().sketch.has_pending_edits() {
                return crate::localization::text(
                    "Apply or discard the other pending edits before changing drawings",
                )
                .into();
            }
            if let Err(reason) = self.current().drawings.detail_source() {
                return crate::localization::text(reason).into();
            }
        }
        if command == Command::Extension("drawing-pdf")
            && let Err(reason) = self.drawing_pdf_entry()
        {
            return crate::localization::feedback(&reason);
        }
        if command == Command::Extension("cut-list")
            && let Err(reason) = self.panel_cut_list_entry()
        {
            return crate::localization::feedback(reason);
        }
        if matches!(
            command,
            Command::SheetFlange
                | Command::SheetMarks
                | Command::SheetFasteners
                | Command::SheetView
        ) && let Err(reason) = self.sheet_action_ready(command)
        {
            return crate::localization::text(&reason).into();
        }
        let hint = self
            .shortcuts
            .hint(command, &self.shortcut_context(ctx))
            .map(|key| format!("{label} · {key}"))
            .unwrap_or_else(|| label.into());
        if let Command::Drawing(tool) = command {
            let help = match tool {
                crate::drawings::DrawingTool::DraftDimension => {
                    Some("Measure between two points on the sheet in paper millimeters.")
                }
                crate::drawings::DrawingTool::Dimension => Some(
                    "Measure native model corners in a model view and place an associative dimension.",
                ),
                _ => None,
            };
            if let Some(help) = help {
                return format!("{hint}\n{}", crate::localization::text(help));
            }
        }
        if let Command::Draw(tool) = command {
            format!(
                "{hint}\n{} {}",
                crate::localization::text("Command:"),
                tool.usage()
            )
        } else {
            hint
        }
    }
    fn drawing_title_edit_open(&self) -> bool {
        self.mode == Mode::Drawings && self.current().drawings.title_edit_open()
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.startup_update.modal_visible()
            || self.current().ground_editor.is_some()
            || self.current().sketch.gizmo_custom_orientation_open()
            || self.drawing_title_edit_open()
        {
            return;
        }
        if self.handle_model_clipboard(ctx) {
            return;
        }
        let shell_interaction = self.find_open
            || self.file_action.is_some()
            || self.recovery_open
            || self.replacement.is_some()
            || self.shortcut_help
            || self.history_open
            || self.import_open
            || self.settings_open
            || self.library_management_open
            || self.close_confirm
            || self.close_project_confirm.is_some()
            || self.parameter_leave.is_some();
        let shell_interaction = shell_interaction
            || self.current().exchange.drawing_pdf_open()
            || self.current().exchange.panel_cut_list_open()
            || self.current().equipment_catalog.is_some()
            || self.current().planting_catalog;
        if !shell_interaction && self.current().sketch.gizmo_reference_picking() {
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                self.current_mut().sketch.cancel_gizmo_reference_pick();
                self.message = crate::localization::localized_format!(
                    "Gizmo reference picking cancelled",
                    "Auswahl des Bezugsobjekts abgebrochen"
                );
                self.message_error = false;
                ctx.request_repaint();
            }
            return;
        }
        let exact_gizmo_entry = crate::modeling::exact_gizmo_entry_open(ctx);
        if (!shell_interaction && !exact_gizmo_entry) || self.settings_open {
            crate::controls::dismiss_inspector_help(
                ctx,
                self.settings_open.then(settings::window_layer),
            );
        }
        // egui clears keyboard focus for Escape before this application pass.
        // Remember text ownership so that same key cannot also cancel a tool.
        if (shell_interaction
            || (!exact_gizmo_entry
                && self.render_preview.is_none()
                && !self.current().sketch.symbol_library_active()
                && (ctx.text_edit_focused() || self.text_input_was_focused)))
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            if self.replacement.is_some() {
                if !self.file_busy() {
                    self.replacement = None;
                    self.file_action = None;
                    self.file_document = None;
                }
            } else if self.file_action.is_some() {
                if !self.file_busy() {
                    self.include_draft = None;
                    self.file_action = None;
                    self.file_document = None;
                }
            } else if self.recovery_open {
                if !self.file_busy() {
                    self.recovery_open = false;
                }
            } else if self.current().exchange.drawing_pdf_open() {
                self.current_mut().exchange.cancel_drawing_pdf();
            } else if self.current().exchange.panel_cut_list_open() {
                self.current_mut().exchange.close_panel_cut_list();
            } else if self.current().equipment_catalog.is_some() {
                self.current_mut().equipment_catalog = None;
            } else if self.current().planting_catalog {
                self.current_mut().planting_catalog = false;
            } else if self.find_open {
                self.find_open = false;
            } else if self.shortcut_help {
                self.shortcut_help = false;
            } else if self.import_open {
                self.import_open = false;
            } else if self.history_open {
                self.history_open = false;
            } else if self.library_management_open {
                self.library_management_open = false;
            } else if self.settings_open {
                self.settings_open = false;
            } else if self.close_confirm {
                self.cancel_close();
            } else if self.close_project_confirm.is_some() {
                self.close_project_confirm = None;
            } else if self.parameter_leave.is_some() {
                if let Err(error) = self.resolve_parameter_leave(parameter_leave::LeaveChoice::Stay)
                {
                    self.message = error;
                    self.message_error = true;
                }
            } else if self.current().sketch.viewport_dimension_input_focused()
                && !egui::Popup::is_any_open(ctx)
            {
                self.current_mut().sketch.cancel_model();
            } else if self.current().sketch.inline_input_active() {
                // One Escape in a dimension field drops the pending creation.
                self.current_mut().sketch.cancel_inline_creation();
            }
            self.focus_search = false;
            self.focus_command = false;
            ctx.memory_mut(|memory| {
                if let Some(focused) = memory.focused() {
                    memory.surrender_focus(focused);
                }
            });
        }
        let mut context = self.shortcut_context(ctx);
        if (self.current().sketch.model_active() || self.current().sketch.waiting_for_draw_point())
            && crate::point_entry::starts_typing(ctx)
        {
            context.text_input = true;
        }
        if self.mode == Mode::Model
            && !context.blocked
            && !context.text_input
            && !self.text_input_was_focused
            && self.current().sketch.machining_viewport_owns_tab(ctx)
        {
            let keys = ctx.input_mut(|input| {
                if !input.focused || input.pointer.any_pressed() {
                    return Vec::new();
                }
                let mut keys = Vec::new();
                input.events.retain(|event| match event {
                    egui::Event::Key {
                        key: egui::Key::Tab,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } if matches!(*modifiers, egui::Modifiers::NONE | egui::Modifiers::ALT) => {
                        keys.push(modifiers.alt);
                        false
                    }
                    _ => true,
                });
                keys
            });
            if !keys.is_empty() {
                for switch_face in keys {
                    self.current_mut()
                        .sketch
                        .machining_coordinate_key(switch_face);
                }
                ctx.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
                ctx.request_repaint();
            }
        }
        // While a wall, fence or slab path is drawn, Enter finishes the path,
        // Escape cancels only the drawing and Backspace removes the last
        // corner; none of them applies or discards the whole form.
        if self.mode == Mode::Model
            && !context.blocked
            && !context.text_input
            && !self.text_input_was_focused
            && self.current().sketch.model_active()
        {
            for (key, gesture) in [
                (egui::Key::Enter, crate::modeling::OutlineKey::Finish),
                (egui::Key::Escape, crate::modeling::OutlineKey::Cancel),
                (
                    egui::Key::Backspace,
                    crate::modeling::OutlineKey::RemoveLast,
                ),
            ] {
                if key == egui::Key::Enter && crate::modeling::diagram::choice_grid_focused(ctx) {
                    continue;
                }
                let pressed = ctx.input(|input| {
                    input.events.iter().any(|event| {
                        matches!(
                            event,
                            egui::Event::Key {
                                key: k,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                                ..
                            } if *k == key
                        )
                    })
                });
                if pressed
                    && let Some(message) = self.current_mut().sketch.model_outline_key(gesture)
                {
                    ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key));
                    self.message = message.into();
                    self.message_error = false;
                    ctx.request_repaint();
                }
            }
        }
        let stair_enter = self.mode == Mode::Model && self.current().sketch.uses_stair_enter();
        if self.mode == Mode::Model
            && !context.blocked
            && !context.text_input
            && !self.text_input_was_focused
            && self.current().sketch.model_active()
            && !self.current().sketch.operation_handles_enter()
            && !crate::controls::inspector_help_focused(ctx)
            && !crate::modeling::fillet_choice_focused(ctx)
            && !crate::modeling::diagram::choice_grid_focused(ctx)
            && let Some(modifiers) = ctx.input_mut(|input| {
                if !input.focused
                    || input.pointer.any_pressed()
                    || input
                        .events
                        .iter()
                        .any(|event| matches!(event, egui::Event::Text(_) | egui::Event::Paste(_)))
                {
                    return None;
                }
                let mut pressed = None;
                input.events.retain(|event| match event {
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        modifiers,
                        pressed: true,
                        repeat: false,
                        ..
                    } if *modifiers == egui::Modifiers::NONE
                        || stair_enter && *modifiers == egui::Modifiers::SHIFT =>
                    {
                        pressed.get_or_insert(*modifiers);
                        false
                    }
                    _ => true,
                });
                pressed
            })
        {
            if stair_enter {
                self.current_mut().sketch.queue_stair_enter(modifiers.shift);
            } else {
                self.end_model_tool();
            }
            ctx.request_repaint();
        }
        let frame = self
            .shortcut_runtime
            .collect(ctx, &self.shortcuts, &context);
        for (action, binding) in frame.actions.into_iter().zip(frame.bindings) {
            match action {
                ShortcutAction::Command(command) => {
                    if self.enabled(command) {
                        self.execute(command, &[], Channel::Ui);
                    } else {
                        // A consumed key must say why nothing started.
                        self.message = crate::localization::localized_format!(
                            "{} ({}) is not available here",
                            "{} ({}) ist hier nicht verfügbar",
                            binding.label,
                            binding.chord.label()
                        );
                        self.message_error = false;
                    }
                }
                ShortcutAction::FindTool => self.focus_search = true,
                ShortcutAction::FocusCommand => self.focus_command = true,
                ShortcutAction::NextWorkspace | ShortcutAction::PreviousWorkspace => {
                    // Let a focused split control reach its neighboring target.
                    if self.mode == Mode::Sketch && crate::ribbon_ui::sketch_split_focused(ctx) {
                        continue;
                    }
                    // While drawing, Tab enters the dimension fields beside the
                    // preview instead of switching workbenches (CAD-384).
                    if self.current().sketch.inline_fields_visible() {
                        self.current_mut()
                            .sketch
                            .focus_inline_field(action == ShortcutAction::NextWorkspace);
                        continue;
                    }
                    // Likewise for a wall path's Length/Angle fields (CAD-427).
                    if self.current().sketch.model_outline_inline_visible() {
                        self.current_mut()
                            .sketch
                            .focus_model_outline_inline(action == ShortcutAction::NextWorkspace);
                        continue;
                    }
                    if ((self.mode == Mode::Model && self.current().sketch.model_active())
                        || self.mode == Mode::Drawings
                        || self.mode == Mode::Export
                        || (self.mode == Mode::Parameters && self.tab == project::MATERIALS_TAB))
                        && crate::controls::inspector_form_visible(ctx)
                    {
                        continue;
                    }
                    if self.mode == Mode::Parameters
                        && self.tab == project::PARAMETERS_TAB
                        && self.current().editor.search_clear_focused(ctx)
                    {
                        continue;
                    }
                    // Cycle the ribbon's visible workbenches in their chosen order.
                    if let Some(category) = self.active_architecture_category() {
                        self.cycle_architecture_category(
                            category,
                            action == ShortcutAction::NextWorkspace,
                        );
                        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
                        continue;
                    }
                    // Enter the workspace's primary action before changing workbenches.
                    if (matches!(self.mode, Mode::Model | Mode::Export)
                        || (self.mode == Mode::Parameters
                            && matches!(self.tab, 0 | project::MATERIALS_TAB)))
                        && crate::controls::workspace_entry_accepts_tab(
                            ctx,
                            action == ShortcutAction::NextWorkspace,
                        )
                    {
                        continue;
                    }
                    let project = self.mode.top_level() == Mode::Parameters;
                    let visible_mode = if project { Mode::Parameters } else { self.mode };
                    let selected = if project {
                        self.project_tab_index()
                    } else {
                        self.tab
                    };
                    let order: Vec<usize> = if project {
                        (0..self.registry.workspace(visible_mode).tabs.len())
                            .filter(|&index| !self.project_tab_blocked(index))
                            .collect()
                    } else {
                        self.ribbon_tabs().into_iter().map(|(i, _)| i).collect()
                    };
                    let count = order.len();
                    let at = order.iter().position(|i| *i == selected).unwrap_or(0);
                    let next = order[if action == ShortcutAction::NextWorkspace {
                        (at + 1) % count
                    } else {
                        (at + count - 1) % count
                    }];
                    if project {
                        self.select_project_tab(next);
                    } else {
                        self.tab = next;
                    }
                    ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
                    self.message = crate::localization::localized_format!(
                        "{} workspace",
                        "Arbeitsbereich {}",
                        self.registry.workspace(visible_mode).tabs[next].title
                    );
                    self.message_error = false;
                }
                ShortcutAction::Fit => self.current_mut().sketch.request_fit(),
                ShortcutAction::Home => self.current_mut().sketch.home_view(),
                ShortcutAction::Projection => {
                    let camera = &mut self.current_mut().sketch.camera;
                    camera.perspective = !camera.perspective;
                }
                ShortcutAction::Transform => {
                    if !self.current().sketch.measurement.active() {
                        self.current_mut().sketch.toggle_transform();
                    }
                }
                ShortcutAction::Cancel => {
                    if self.current().sketch.measurement.active() {
                        self.close_measurement();
                    } else if self.mode == Mode::Model
                        && self.current_mut().sketch.cancel_thread_receiver_pick()
                    {
                        self.message = "Receiving Part picking cancelled".into();
                        self.message_error = false;
                        ctx.request_repaint();
                        continue;
                    } else if self.mode == Mode::Model
                        && self.current_mut().sketch.cancel_loft_profile_pick()
                    {
                        self.message =
                            crate::localization::text("Loft profile selection cancelled.").into();
                        self.message_error = false;
                        ctx.request_repaint();
                        continue;
                    } else if self.mode == Mode::Model
                        && self
                            .current_mut()
                            .sketch
                            .cancel_sheet_sketch_reference_pick()
                    {
                        self.message =
                            crate::localization::text("Sketch line selection cancelled.").into();
                        self.message_error = false;
                        ctx.request_repaint();
                        continue;
                    } else if self.mode == Mode::Sketch && self.current().sketch.picking {
                        self.execute(Command::AbortSketch, &[], Channel::Ui);
                        continue;
                    } else if self.mode == Mode::Drawings {
                        let editor = &mut self.current_mut().drawings;
                        if !editor.cancel_canvas_tool() {
                            if editor.clear_view_selection() {
                                self.message = crate::localization::localized_format!(
                                    "Model view selection cleared",
                                    "Auswahl der Modellansicht aufgehoben"
                                );
                                self.message_error = false;
                                ctx.request_repaint();
                            }
                            continue;
                        }
                    } else if self.mode == Mode::Export {
                        self.execute(Command::Discard, &[], Channel::Ui);
                    } else if self.current().sketch.symbol_active() {
                        self.current_mut().sketch.cancel_symbol_tool();
                    } else {
                        self.current_mut().sketch.cancel();
                    }
                    self.message = "Interaction cancelled".into();
                    self.message_error = false;
                }
                ShortcutAction::Pan(_) => {}
            }
        }
        if self.mode.top_level() != Mode::Parameters
            && !self.shortcut_context(ctx).blocked
            && !self.focus_search
            && !self.focus_command
            && !ctx.text_edit_focused()
            && self
                .current_mut()
                .sketch
                .camera
                .pan_keyboard(frame.pan, ctx.input(|i| i.stable_dt))
        {
            ctx.request_repaint();
        }
    }
    /// Replace a "Building native … preview" status once that preview is
    /// ready or has failed, so the status line agrees with the form (CAD-347).
    fn settle_preview_status(&mut self) {
        let p = self.current();
        if !p.sketch.model_active() {
            return;
        }
        let label = p.sketch.model_label();
        if let Some((message, error)) = settled_preview_status(
            &self.message,
            label,
            p.sketch.model_can_apply(&p.session, &p.resources),
            p.sketch.model_error(),
        ) {
            self.message = message;
            self.message_error = error;
        }
    }
    /// One application frame with its response-trace records (CAD-347).
    /// The native window and the headless timing harness both enter here.
    pub fn show_frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let frame = crate::response_trace::begin_frame(&ctx);
        self.show(ui);
        let mode = if self.welcome {
            "Welcome"
        } else {
            self.mode.title()
        };
        crate::response_trace::end_frame(&ctx, frame, mode, &self.message);
    }
    /// Current workspace mode.
    pub fn mode(&self) -> Mode {
        self.mode
    }
    /// The status line shown to the operator, and whether it reports an error.
    pub fn status(&self) -> (&str, bool) {
        (&self.message, self.message_error)
    }
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let language = self.language();
        let _language = crate::localization::enter(language);
        ui.ctx()
            .accesskit_node_builder(egui::accesskit_root_id(), |node| {
                node.set_language(language.tag());
            });
        #[cfg(target_os = "macos")]
        crate::window_resize::show(ui);
        let ctx = ui.ctx().clone();
        self.update_ui_scale(&ctx);
        self.run_control_command(&ctx);
        if self.run_external_jobs() {
            ctx.request_repaint();
        }
        if self.tick_reviews() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        if !self.welcome && self.current().view_restore_pending && {
            let macos = ctx.os() == egui::os::OperatingSystem::Mac;
            ctx.input(|i| {
                i.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Text(_)
                            | egui::Event::Paste(_)
                            | egui::Event::Key { pressed: true, .. }
                            | egui::Event::PointerButton { pressed: true, .. }
                            | egui::Event::MouseWheel { .. }
                    ) || macos && crate::camera_gestures::is_twist(event)
                })
            })
        } {
            self.cancel_pending_view_restore();
        }
        self.poll_recents(&ctx);
        self.poll_preferences();
        self.poll_library(&ctx);
        self.poll_examples(&ctx);
        self.drive_capture(&ctx);
        if self.drive_document_opens(&ctx) {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        // The Library gets this frame's query, selection, and close events before a Place reply.
        let defer_library_placement = !self.welcome
            && self.current().sketch.symbol_library_active()
            && self
                .pending_files
                .values()
                .any(|pending| matches!(pending, PendingFile::SymbolOpen { place: true, .. }));
        if !defer_library_placement {
            self.poll_files();
        }
        self.drive_connection_hardware_reads();
        self.handle_close_request(&ctx);
        // The preview owns input, including Escape and Cmd/Ctrl+W. Never route
        // a preview gesture or save shortcut to the project underneath it.
        if self.show_dxf_preview(ui) {
            return;
        }
        self.prepare_startup_update_frame(&ctx);
        let help_open = context_help::modal_open(&ctx);
        controls::block_modal_background(
            ui,
            help_open
                || self.close_confirm
                || self.startup_update.modal_visible()
                || self.close_project_confirm.is_some()
                || self.parameter_leave.is_some()
                || self.import_open
                || self.render_preview.is_some()
                || self.file_action.is_some()
                || self.replacement.is_some()
                || (!self.welcome
                    && (self.current().exchange.panel_cut_list_open()
                        || self.current().sketch.gizmo_custom_orientation_open()
                        || self.current().sketch.symbol_library_active()
                        || self.current().equipment_catalog.is_some()
                        || self.current().planting_catalog
                        || self.current().ground_editor.is_some())),
        );
        if self.welcome {
            self.show_welcome(ui);
            self.show_startup_update(&ctx);
            return;
        }
        if let Some(factory) = &self.measurement_backends {
            for p in &mut self.projects {
                if !p.sketch.measurement.has_factory() {
                    p.sketch.measurement.set_factory(factory.clone());
                }
            }
        }
        let active = self.active;
        let viewport = matches!(self.mode, Mode::Sketch | Mode::Model | Mode::Motion)
            && !self.force_workspace_active();
        for (index, p) in self.projects.iter_mut().enumerate() {
            if index != active || !viewport {
                p.sketch.measurement.suspend();
            }
        }
        if let Some(factory) = &self.export_backends {
            for p in &mut self.projects {
                if !p.exchange.has_backend()
                    && let Err(error) = p.exchange.set_backend(factory())
                {
                    self.message = error;
                    self.message_error = true;
                }
            }
        }
        for (index, p) in self.projects.iter_mut().enumerate() {
            p.exchange.poll(&p.session);
            if index != active
                && let Some(notice) = p.exchange.take_notice()
            {
                p.status = Some(notice);
            }
            if p.exchange.pending() {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
        }
        self.poll_print(&ctx);
        self.schedule_recovery(&ctx);
        if let Some(factory) = &self.drawing_backends {
            for project in &mut self.projects {
                if !project.drawings.has_backend_factory() {
                    project.drawings.set_backend_factory(factory.clone());
                }
            }
        }
        if let Some(factory) = &self.scene_backends {
            for project in &mut self.projects {
                if !project.scene.has_backend() {
                    project.scene.set_backend(factory());
                }
            }
        }
        if let Some(checker) = &self.repair_set_checker {
            for project in &mut self.projects {
                if !project.sketch.has_repair_set_checker() {
                    project.sketch.set_repair_set_checker(checker.clone());
                }
            }
        }
        if let Some(factory) = &self.sketch_queries {
            for project in &mut self.projects {
                if !project.sketch.has_query_factory() {
                    project.sketch.set_query_factory(factory.clone());
                }
            }
        }
        if let Some(factory) = &self.model_backends {
            for project in &mut self.projects {
                if !project.sketch.has_model_backend() {
                    project.sketch.set_model_backend(factory());
                }
                if !project.sketch.material_library().has_backend() {
                    project.sketch.material_library_mut().set_backend(factory());
                }
                if !project.sketch.has_assembly_backend() {
                    project.sketch.set_assembly_backend(factory());
                }
                if !project.sketch.has_transfer_backend() {
                    project.sketch.set_transfer_backend(factory());
                }
                if !project.sketch.has_external_backend() {
                    project.sketch.set_external_backend(factory());
                }
                if !project.sketch.has_symbol_backend() {
                    project.sketch.set_symbol_backend(factory());
                }
            }
        }
        if let Some(factory) = &self.external_queries {
            for project in &mut self.projects {
                if !project.sketch.has_external_query_backend() {
                    match factory() {
                        Ok(backend) => project.sketch.set_external_query_backend(backend),
                        Err(error) => {
                            self.message = error;
                            self.message_error = true;
                        }
                    }
                }
            }
        }
        if let Some(factory) = &self.assembly_queries {
            for project in &mut self.projects {
                if !project.sketch.has_assembly_query_factory() {
                    project.sketch.set_assembly_query_factory(factory.clone());
                }
            }
        }
        {
            let whole_model = matches!(self.mode, Mode::Motion | Mode::Render | Mode::Export);
            let project = self.current_mut();
            project
                .sketch
                .sync_submodel(&project.session, &mut project.scene, whole_model);
            if let Some(preview) = project
                .sketch
                .committed_model_preview(&project.session, &project.resources)
            {
                let _ = project.scene.publish_committed_preview(
                    project.session.document(),
                    &project.resources,
                    project.session.revision(),
                    preview,
                );
            }
            project.scene.tick_project(
                project.session.document(),
                &project.resources,
                project.session.revision(),
                ctx.input(|i| i.time),
            );
            if project.scene.pending() {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
            if project
                .sketch
                .poll_model(&project.session, &project.resources)
            {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
        }
        self.close_applied_shared_geometry();
        self.settle_preview_status();
        let command_chord =
            ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, egui::Key::Backtick));
        if command_chord
            && ui.is_enabled()
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && !self.close_confirm
            && !self.current().sketch.model_deletion_pending()
        {
            self.focus_command = true;
        }
        if !help_open {
            self.handle_shortcuts(&ctx);
        }
        egui::Panel::top("header")
            .frame(
                egui::Frame::new()
                    .fill(crate::theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(8, 2)),
            )
            .show(ui, |ui| self.header(ui));
        self.show_shared_geometry_controls(ui);
        // Tab strip plus the tool strip with its labels and captions, so tool
        // labels never extend under the content panels (CAD-154).
        if self.mode.top_level() == Mode::Parameters {
            self.project_tabs(ui);
        } else {
            let category = self.active_architecture_category();
            let tab = &self.registry.workspace(self.mode).tabs[self.effective_ribbon_tab()];
            let tool_height = if self.choosing_sketch_plane() {
                crate::ribbon_ui::workspace_tool_height()
            } else {
                crate::ribbon_ui::tools_height(
                    &self.registry,
                    self.mode,
                    tab,
                    self.current().sketch.editing,
                    category,
                )
            };
            egui::Panel::top("ribbon")
                .exact_size(RIBBON_TAB_STRIP + tool_height + RIBBON_BOTTOM_PAD)
                .frame(egui::Frame::new())
                .show(ui, |ui| self.ribbon(ui));
        }
        egui::Panel::bottom("command-entry")
            .frame(
                egui::Frame::new()
                    .fill(Color32::BLACK)
                    .inner_margin(egui::Margin::symmetric(8, 3)),
            )
            .show(ui, |ui| self.command_line(ui));
        self.sync_sheet_pattern(&ctx);
        crate::viewport::record_export_view(&ctx, self.viewport_png.needs_frame());
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(crate::theme::PANEL))
            .show(ui, |ui| {
                if self.show_sheet_pattern(ui) {
                    return;
                }
                if self.mode == Mode::Render {
                    self.show_studio(ui);
                } else if self.mode == Mode::Parameters {
                    self.project_workspace(ui);
                } else if self.mode == Mode::Export {
                    self.show_export_workspace(ui);
                } else if self.force_workspace_active() {
                    let project = self.current_mut();
                    let can_edit = !project.pending_edits();
                    project.simulation.show(
                        ui,
                        &mut project.session,
                        &project.scene,
                        project.sketch.model_tree_mut(),
                        can_edit,
                    );
                } else if self.mode == Mode::Drawings {
                    let blueprint = self.preferences.drawing_blueprint;
                    let p = self.current_mut();
                    let before = p.session.revision();
                    *p.drawings.blueprint() = blueprint;
                    p.drawings.show(ui, &mut p.session);
                    let changed = p.session.revision() != before;
                    let selected = *p.drawings.blueprint();
                    if selected != blueprint {
                        let mut preferences = self.preferences.clone();
                        preferences.drawing_blueprint = selected;
                        self.apply_preferences(preferences);
                    }
                    if changed {
                        self.message = "Drawing source updated · one undoable edit".into();
                        self.message_error = false;
                        ctx.request_repaint();
                    }
                } else {
                    let sketch_mode = self.mode == Mode::Sketch;
                    let mode = self.mode;
                    let repeat_label = self
                        .last_model_tool
                        .map(|(_, command)| self.command_label(command));
                    let architecture = mode == Mode::Model
                        && self.registry.workspace(Mode::Model).tabs[self.tab].title
                            == "Architecture";
                    let model_start_command = Command::Modeling(crate::modeling::ModelingTool::Box);
                    let model_start_enabled = self.enabled(model_start_command);
                    let guide_visible = !self.preferences.hide_model_start_guide;
                    let p = self.current_mut();
                    p.sketch.set_architecture_active(architecture, &p.session);
                    p.sketch.set_workspace_mode(mode);
                    let before = p.session.revision();
                    p.sketch.set_measure_pin_allowed(
                        !p.editor.dirty() && !p.drawings.dirty() && !p.exchange.dirty(),
                    );
                    let modeling_before = p.sketch.model_active();
                    let import_before = p.sketch.mechanical_import_active();
                    let import_ready_before =
                        import_before && p.sketch.mechanical_import().can_apply(&p.session);
                    let sketch_before = p.sketch.editing || p.sketch.picking;
                    let model_start = p.sketch.show_project_with_start(
                        ui,
                        &mut p.session,
                        sketch_mode,
                        &mut p.scene,
                        &p.resources,
                        (guide_visible && !p.model_guide_dismissed).then_some((
                            model_start_enabled,
                            &mut p.model_guide_remember_dismissal,
                        )),
                    );
                    let sheet_view_requested = p.sketch.take_sheet_view_request();
                    let prerequisite_model_requested = p.sketch.take_prerequisite_model_request();
                    let confirmation_error = p
                        .sketch
                        .finish_model_confirmation(&mut p.session, &p.resources)
                        .err();
                    if let Some(delay) = p.scene.quality_wakeup(ctx.input(|i| i.time)) {
                        ctx.request_repaint_after(delay);
                    }
                    let sketch_opened = !sketch_mode && p.sketch.editing;
                    let sketch_closed =
                        sketch_mode && sketch_before && !p.sketch.editing && !p.sketch.picking;
                    let modeling_cancelled = modeling_before
                        && !p.sketch.model_active()
                        && p.session.revision() == before;
                    if p.session.revision() != before {
                        if modeling_before && !p.sketch.model_active() {
                            p.sheet_pattern.set_authoring(false);
                        }
                        let label = p
                            .session
                            .activity()
                            .last()
                            .map(|a| a.label.clone())
                            .unwrap_or_else(|| "Sketch updated".into());
                        let model_ended = modeling_before && !p.sketch.model_active();
                        self.message = label;
                        self.message_error = false;
                        if model_ended && let Some(tool) = &repeat_label {
                            self.message = crate::localization::localized_format!(
                                "{} · right-click repeats {tool}",
                                "{} · Rechtsklick wiederholt {tool}",
                                self.message
                            );
                        }
                        ctx.request_repaint();
                    } else if let Some(error) = confirmation_error {
                        self.message = error;
                        self.message_error = true;
                    } else if let Some((message, error)) = mechanical_imports::status_after_frame(
                        p,
                        import_before,
                        import_ready_before,
                    ) && (self.message != message || self.message_error != error)
                    {
                        self.message = message;
                        self.message_error = error;
                        ctx.request_repaint();
                    } else if modeling_cancelled {
                        self.message = "Modeling cancelled · document unchanged".into();
                        self.message_error = false;
                    }
                    if sheet_view_requested {
                        self.execute(Command::SheetView, &[], Channel::Ui);
                        ctx.request_repaint();
                    }
                    if prerequisite_model_requested {
                        self.execute(Command::Mode(Mode::Model), &[], Channel::Ui);
                        ctx.request_repaint();
                    }
                    if let Some(action) = model_start {
                        match action {
                            crate::controls::WorkspaceEmptyAction::Start => {
                                self.execute(model_start_command, &[], Channel::Ui);
                            }
                            crate::controls::WorkspaceEmptyAction::Dismiss { remember } => {
                                self.current_mut().model_guide_dismissed = true;
                                if remember {
                                    let mut preferences = self.preferences.clone();
                                    preferences.hide_model_start_guide = true;
                                    self.apply_preferences(preferences);
                                }
                            }
                        }
                        ctx.request_repaint();
                    }
                    // CAD-413: remember the Model tool's repeatable settings
                    // while it runs; act on a plain viewport right-click.
                    let p = self.current();
                    if p.sketch.model_active()
                        && let Some(settings) = p.sketch.model_tool_settings()
                    {
                        self.last_model_settings = Some(settings);
                    }
                    match self.current_mut().sketch.take_model_right_click() {
                        Some(crate::sketch_editor::ModelRightClick::EndTool) => {
                            self.end_model_tool();
                            ctx.request_repaint();
                        }
                        Some(crate::sketch_editor::ModelRightClick::RepeatTool) => {
                            self.repeat_model_tool();
                            ctx.request_repaint();
                        }
                        None => {}
                    }
                    if sketch_opened {
                        self.mode = Mode::Sketch;
                        self.tab = 0;
                        ctx.request_repaint();
                    } else if sketch_closed {
                        self.mode = Mode::Model;
                        self.tab = 0;
                        if let Err(error) = self.resume_sheet_flange(Channel::Ui, false) {
                            self.message = error;
                            self.message_error = true;
                        }
                        ctx.request_repaint();
                    }
                }
            });
        self.render_window(&ctx);
        let can_place_project = self.project_reference_from_library_ready();
        let catalogue_status = self.library.catalogue_status();
        let project = &mut self.projects[self.active];
        project.sketch.show_symbol_library(
            &ctx,
            &mut project.session,
            &project.resources,
            catalogue_status,
            can_place_project,
        );
        if defer_library_placement {
            let previous = self.pending_files.len();
            self.poll_files();
            if previous != self.pending_files.len() {
                ctx.request_repaint();
            }
        }
        self.poll_symbol_actions();
        self.show_equipment_catalog(&ctx);
        self.show_planting_catalog(&ctx);
        self.show_ground(&ctx);
        self.drawing_pdf_dialog(&ctx);
        self.panel_cut_list_dialog(&ctx);
        self.file_windows(&ctx);
        if self.history_open {
            let mut open = self.history_open;
            egui::Window::new(crate::localization::text("Command and MCP history"))
                .id(egui::Id::new("command-and-mcp-history"))
                .open(&mut open)
                .show(&ctx, |ui| {
                    self.external_control_panel(ui);
                });
            self.history_open = open;
        }
        self.import_window(&ctx);
        if !self.welcome && self.mode == Mode::Model {
            let p = self.current_mut();
            if let Some(editor) = &mut p.sketch.generator
                && let Some(command) = editor.window(&ctx, &p.session, &p.resources)
            {
                self.execute(command, &[], Channel::Ui);
                ctx.request_repaint();
            }
            if self.file_action.is_none()
                && self
                    .current_mut()
                    .sketch
                    .generator
                    .as_mut()
                    .is_some_and(|e| e.take_browse())
            {
                self.file_action = Some(FileAction::ScriptEditor);
                self.file_document = Some(self.current().local_id);
                self.file_path.clear();
                self.picker_started = false;
                ctx.request_repaint();
            }
        }
        self.settings_window(&ctx);
        self.library_management(&ctx);
        if self.shortcut_help {
            egui::Window::new(crate::localization::text("Keyboard shortcuts")).id(egui::Id::new("keyboard-shortcuts")).open(&mut self.shortcut_help).show(&ctx,|ui|{
                ui.label(crate::localization::text("WASD pans the view. Tab / Shift+Tab cycles ribbon workspaces. Text inputs keep their typing and Tab behavior."));
                egui::ScrollArea::vertical().max_height(460.).show(ui,|ui|{egui::Grid::new("shortcut-list").striped(true).show(ui,|ui|{ui.strong(crate::localization::text("Key"));ui.strong(crate::localization::text("Context"));ui.strong(crate::localization::text("Action"));ui.end_row();for binding in self.shortcuts.bindings(){ui.monospace(binding.chord.label());ui.label(binding.scope.label());ui.label(binding.label);ui.end_row();}});});
            });
        }
        if !self.current().sketch.measurement.active()
            && let Some((mode, tab)) = self.current_mut().measure_return_view.take()
        {
            self.mode = mode;
            self.tab = tab;
            ctx.request_repaint();
        }
        self.show_parameter_leave_dialog(&ctx);
        self.show_close_project_dialog(&ctx);
        self.show_close_dialog(&ctx);
        self.show_startup_update(&ctx);
        self.dialog_command_line(&ctx, command_chord);
        context_help::show(self, &ctx);
        self.drive_viewport_png(&ctx);
        self.remember_current_view();
        self.text_input_was_focused = ctx.text_edit_focused();
    }
}
fn building_preview_status(label: &str) -> String {
    format!("Building native {label} preview · document unchanged")
}

fn displayed_status(status: &str) -> std::borrow::Cow<'_, str> {
    use crate::localization::{Language, current, localized_format, text};
    if current() == Language::German {
        if let Some(label) = status
            .strip_prefix("Building native ")
            .and_then(|inner| inner.strip_suffix(" preview · document unchanged"))
        {
            let label = text(label);
            return localized_format!(
                "Building native {label} preview · document unchanged",
                "Native Vorschau für {label} wird erstellt · Dokument unverändert"
            )
            .into();
        }
        if let Some(label) = status
            .strip_prefix("Native ")
            .and_then(|inner| inner.strip_suffix(" preview ready · document unchanged"))
        {
            let label = text(label);
            return localized_format!(
                "Native {label} preview ready · document unchanged",
                "Native Vorschau für {label} bereit · Dokument unverändert"
            )
            .into();
        }
        if let Some((label, error)) = status.split_once(" preview failed · ") {
            let label = text(label);
            let error = text(error);
            return localized_format!(
                "{label} preview failed · {error}",
                "Vorschau für {label} fehlgeschlagen · {error}"
            )
            .into();
        }
    }
    text(status).into()
}
/// The status that replaces a pending preview status for this tool, if the
/// preview has settled. Other status messages are never replaced.
fn settled_preview_status(
    message: &str,
    label: &str,
    ready: bool,
    error: Option<&str>,
) -> Option<(String, bool)> {
    if message != building_preview_status(label) {
        return None;
    }
    if let Some(error) = error {
        return Some((format!("{label} preview failed · {error}"), true));
    }
    ready.then(|| {
        (
            format!("Native {label} preview ready · document unchanged"),
            false,
        )
    })
}
impl eframe::App for Application {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        {
            crate::native_window::localize_menu(self.language());
            let _language = crate::localization::enter(self.language());
            if let Err(error) = crate::native_window::guard_application_quit(_frame) {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.heading(crate::localization::text("Native close protection unavailable"));
                    ui.label(crate::localization::text("ToskCAD cannot protect unsaved documents from macOS Quit. Editing is unavailable until this window can be protected."));
                    ui.label(crate::localization::feedback(error));
                    if ui.button(crate::localization::text("Close window")).on_hover_text(crate::localization::text("Close this window without entering the editor")).clicked() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                return;
            }
            crate::native_window::feed_trackpad(_frame, ui.ctx());
            crate::native_window::align_title_buttons(_frame, 40.0 * ui.ctx().zoom_factor() as f64);
        }
        crate::quit_shortcut::feed(_frame, ui.ctx());
        self.show_frame(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    struct MemoryStorage;
    #[test]
    fn a_pending_preview_status_settles_to_ready_or_its_error_and_nothing_else_changes() {
        let building = building_preview_status("Thread");
        assert_eq!(
            settled_preview_status(&building, "Thread", false, None),
            None
        );
        assert_eq!(
            settled_preview_status(&building, "Thread", true, None),
            Some((
                "Native Thread preview ready · document unchanged".into(),
                false
            ))
        );
        assert_eq!(
            settled_preview_status(&building, "Thread", false, Some("Length exceeds the body")),
            Some((
                "Thread preview failed · Length exceeds the body".into(),
                true
            ))
        );
        // Another tool's status, or any later message, is left alone.
        assert_eq!(settled_preview_status(&building, "Gear", true, None), None);
        assert_eq!(
            settled_preview_status(
                "Modeling cancelled · document unchanged",
                "Thread",
                true,
                None
            ),
            None
        );
    }
    #[test]
    fn page_drafts_guard_save_history_modeling_and_close_until_explicit_discard() {
        use crate::drawings::DrawingTool;
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.invoke(
            Command::Drawing(DrawingTool::AddPage),
            &[],
            Channel::CommandLine,
        )
        .unwrap();
        assert_eq!(app.mode, Mode::Drawings);
        app.invoke(Command::Drawing(DrawingTool::Text), &[], Channel::Ui)
            .unwrap();
        // A pending note is not a page edit until it is added.
        assert!(!app.current().drawings.dirty());
        let drawings = &mut app.current_mut().drawings;
        *drawings.pending_note_text().unwrap() = "Check hinge clearance".into();
        drawings.finish_placement().unwrap();
        assert!(app.current().drawings.dirty());
        assert!(app.current().dirty());
        assert!(app.should_defer_close());
        for command in [
            Command::Save,
            Command::Undo,
            Command::NewSketch,
            Command::Modeling(crate::modeling::ModelingTool::Box),
        ] {
            assert!(!app.enabled(command));
            assert!(app.invoke(command, &[], Channel::Ui).is_err());
        }
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        assert!(!app.current().drawings.dirty());
        assert!(app.enabled(Command::Save));
        assert!(
            app.invoke(
                Command::Drawing(DrawingTool::AddPage),
                &["unexpected"],
                Channel::CommandLine
            )
            .is_err()
        );
    }
    impl DocumentStorage for MemoryStorage {
        fn save(&mut self, _: &Path, _: &Document) -> Result<(), String> {
            Ok(())
        }
        fn load(&mut self, _: &Path) -> Result<Document, String> {
            Err("No file".into())
        }
        fn save_project(
            &mut self,
            _: &Path,
            _: &ProjectFile,
            _: crate::storage::SaveMode,
        ) -> Result<crate::storage::SavedProject, crate::storage::StorageError> {
            Ok(crate::storage::SavedProject {
                stamp: FileStamp {
                    manifest: multicad_core::project_file::ContentHash::of(b"memory"),
                    length: 1,
                },
                warnings: vec![],
            })
        }
    }
    fn wait_files(app: &mut Application) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !app.pending_files.is_empty() {
            app.poll_files();
            assert!(
                std::time::Instant::now() < deadline,
                "file worker timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    #[test]
    fn invalid_command_arguments_are_rejected_before_side_effects() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        assert!(
            app.invoke(Command::New, &["unexpected"], Channel::CommandLine)
                .is_err()
        );
        assert_eq!(app.projects.len(), 1);
        assert_eq!(app.current().session.revision(), 0);
    }
    #[test]
    fn command_line_parameters_share_history_and_preserve_invalid_drafts() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.invoke(
            Command::Parameter,
            &["width", "mm", "600"],
            Channel::CommandLine,
        )
        .unwrap();
        assert_eq!(app.current().session.revision(), 1);
        assert_eq!(
            app.current()
                .session
                .activity()
                .last()
                .unwrap()
                .actor
                .channel,
            Channel::CommandLine
        );
        assert!(
            app.invoke(
                Command::Parameter,
                &["bad", "mm", "unknown"],
                Channel::CommandLine
            )
            .is_err()
        );
        assert_eq!(app.current().session.revision(), 1);
        assert!(app.current().editor.dirty());
        assert_eq!(app.current().editor.rows[1].name, "bad");
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
        assert_eq!(app.current().editor.rows.len(), 1);
    }
    #[test]
    fn dimension_command_uses_solver_transactions_and_rejects_conflicts() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.invoke(Command::NewSketch, &["xy"], Channel::CommandLine)
            .unwrap();
        app.invoke(
            Command::Draw(DrawTool::Rectangle),
            &["0", "0", "80", "60"],
            Channel::CommandLine,
        )
        .unwrap();
        assert!(
            app.invoke(Command::Dimension, &[], Channel::Ui)
                .unwrap_err()
                .contains("current sketch solution")
        );
        let context = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            context
                .run_ui(egui::RawInput::default(), |ui| app.show(ui))
                .drop_without_applying_deltas();
            if app.invoke(Command::Dimension, &[], Channel::Ui).is_ok() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Current sketch solve never became available"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        app.invoke(Command::Dimension, &["10", "cm"], Channel::CommandLine)
            .unwrap();
        let id = app.current().sketch.selected.unwrap();
        let (source, _, _) = multicad_core::constraint_sketch::source::Source::read(
            app.current().session.document(),
            id,
        )
        .unwrap();
        assert_eq!(source.sketch.constraints.len(), 5);
        let before = app.current().session.document().clone();
        assert!(
            app.invoke(Command::Dimension, &["110", "mm"], Channel::CommandLine)
                .is_err()
        );
        assert_eq!(app.current().session.document(), &before);
        app.invoke(Command::Undo, &[], Channel::CommandLine)
            .unwrap();
        assert_eq!(
            multicad_core::constraint_sketch::source::Source::read(
                app.current().session.document(),
                id
            )
            .unwrap()
            .0
            .sketch
            .constraints
            .len(),
            4
        );
        app.invoke(Command::Mode(Mode::Model), &[], Channel::Ui)
            .unwrap();
        assert!(!app.current().sketch.editing);
        assert!(!app.enabled(Command::Dimension));
    }
    #[test]
    fn sketch_command_line_uses_same_source_and_blocks_invalid_geometry() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.invoke(Command::NewSketch, &["xy"], Channel::CommandLine)
            .unwrap();
        app.invoke(
            Command::Draw(DrawTool::Rectangle),
            &["0", "0", "80", "60"],
            Channel::CommandLine,
        )
        .unwrap();
        let id = app.current().sketch.selected.unwrap();
        assert_eq!(
            multicad_core::sketch::Sketch::read(app.current().session.document(), id)
                .unwrap()
                .0
                .geometry
                .len(),
            4
        );
        let before = app.current().session.document().clone();
        assert!(
            app.invoke(
                Command::Draw(DrawTool::Line),
                &["1", "1", "1", "1"],
                Channel::CommandLine
            )
            .is_err()
        );
        assert_eq!(app.current().session.document(), &before);
        app.invoke(Command::FinishSketch, &[], Channel::CommandLine)
            .unwrap();
        assert!(!app.enabled(Command::Draw(DrawTool::Rectangle)));
        app.invoke(Command::Undo, &[], Channel::CommandLine)
            .unwrap();
        assert!(
            multicad_core::sketch::Sketch::read(app.current().session.document(), id)
                .unwrap()
                .0
                .geometry
                .is_empty()
        );
        // A subsequent parameter command refreshes its clean editor baseline.
        app.invoke(
            Command::Parameter,
            &["width", "mm", "600"],
            Channel::CommandLine,
        )
        .unwrap();
    }
    #[test]
    fn all_drawing_aliases_dispatch_typed_requests_and_invalid_inputs_leave_no_history() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.invoke(Command::NewSketch, &["xy"], Channel::CommandLine)
            .unwrap();
        for (line, count) in [
            ("line 0 0 10 0", 1),
            ("rect 20 0 40 10", 4),
            ("circle 60 0 5", 1),
            ("arc 100 0 110 0 100 10 cw", 1),
            ("polyline 200 0 220 0 220 10 closed", 3),
        ] {
            let before = app.current().session.revision();
            let (command, args) = app.registry.parse_line(line).unwrap();
            let id = app.current().sketch.selected.unwrap();
            let old = multicad_core::constraint_sketch::source::Source::read(
                app.current().session.document(),
                id,
            )
            .unwrap()
            .0;
            app.invoke(command, &args, Channel::CommandLine).unwrap();
            let next = multicad_core::constraint_sketch::source::Source::read(
                app.current().session.document(),
                id,
            )
            .unwrap()
            .0;
            assert_eq!(next.sketch.curves.len(), old.sketch.curves.len() + count);
            assert_eq!(app.current().session.revision(), before + 1);
            assert_eq!(
                app.current()
                    .session
                    .activity()
                    .last()
                    .unwrap()
                    .actor
                    .channel,
                Channel::CommandLine
            );
        }
        let before = app.current().session.document().clone();
        let revision = app.current().session.revision();
        for line in [
            "line 0 0 0 0",
            "circle 0 0 NaN",
            "arc 0 0 10 0 0 11",
            "polyline 0 0 10 0 closed",
            "rect 0 0 10 10 extra",
        ] {
            let (command, args) = app.registry.parse_line(line).unwrap();
            assert!(app.invoke(command, &args, Channel::CommandLine).is_err());
            assert_eq!(app.current().session.document(), &before);
            assert_eq!(app.current().session.revision(), revision);
        }
    }
    #[test]
    fn model_new_sketch_picks_a_plane_and_abort_leaves_source_and_history_unchanged() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.mode = Mode::Model;
        let source = app.current().session.document().clone();
        let revision = app.current().session.revision();
        assert!(!app.enabled(Command::AbortSketch));
        app.invoke(Command::NewSketch, &[], Channel::Ui).unwrap();
        assert_eq!(app.mode, Mode::Sketch);
        assert!(app.current().sketch.picking);
        assert!(!app.current().sketch.editing);
        assert!(app.enabled(Command::AbortSketch));
        app.invoke(Command::AbortSketch, &[], Channel::Ui).unwrap();
        assert_eq!(app.mode, Mode::Model);
        assert!(!app.current().sketch.picking);
        assert_eq!(app.current().session.document(), &source);
        assert_eq!(app.current().session.revision(), revision);
        app.invoke(Command::NewSketch, &[], Channel::Ui).unwrap();
        shortcut_frame(
            &egui::Context::default(),
            &mut app,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert_eq!(app.mode, Mode::Model);
        assert_eq!(app.current().session.document(), &source);
        assert!(app.invoke(Command::AbortSketch, &[], Channel::Ui).is_err());
        // Create engraving never falls back to plane picking.
        let error = app
            .invoke(Command::Engraving, &[], Channel::Ui)
            .unwrap_err();
        assert!(error.contains("Select a planar face"), "{error}");
        assert_eq!(app.mode, Mode::Model);
        assert!(!app.current().sketch.picking);
        assert_eq!(app.current().session.document(), &source);
        app.invoke(Command::NewSketch, &["xy"], Channel::Ui)
            .unwrap();
        assert!(!app.enabled(Command::Engraving));
        assert!(app.invoke(Command::Engraving, &[], Channel::Ui).is_err());
    }
    #[test]
    fn abort_command_withdraws_an_untouched_new_sketch_and_its_history() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        let source = app.current().session.document().clone();
        let undo = app.current().session.can_undo();
        app.invoke(Command::NewSketch, &["xy"], Channel::Ui)
            .unwrap();
        assert_ne!(app.current().session.document(), &source);
        assert!(app.enabled(Command::AbortSketch));
        app.invoke(Command::AbortSketch, &[], Channel::Ui).unwrap();
        assert_eq!(app.mode, Mode::Model);
        assert_eq!(app.current().session.document(), &source);
        assert_eq!(app.current().session.can_undo(), undo);
        assert!(!app.current().session.can_redo());
        assert!(app.enabled(Command::NewSketch));
    }
    #[test]
    fn abort_discards_the_active_tool_but_keeps_committed_sketch_edits() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.invoke(Command::NewSketch, &["xy"], Channel::Ui)
            .unwrap();
        app.invoke(
            Command::Draw(DrawTool::Circle),
            &["0", "0", "5"],
            Channel::CommandLine,
        )
        .unwrap();
        app.current_mut().sketch.set_tool(DrawTool::Line).unwrap();
        let committed = app.current().session.document().clone();
        let revision = app.current().session.revision();
        let undo = app.current().session.can_undo();
        app.invoke(Command::AbortSketch, &[], Channel::Ui).unwrap();
        assert_eq!(app.mode, Mode::Model);
        assert!(!app.current().sketch.editing);
        assert_eq!(app.current().sketch.tool, None);
        assert_eq!(app.current().session.document(), &committed);
        assert_eq!(app.current().session.revision(), revision);
        assert_eq!(app.current().session.can_undo(), undo);
        // Finish keeps its meaning: same exit, same committed source.
        app.invoke(Command::NewSketch, &["xz"], Channel::Ui)
            .unwrap();
        let revision = app.current().session.revision();
        app.invoke(Command::FinishSketch, &[], Channel::Ui).unwrap();
        assert_eq!(app.mode, Mode::Model);
        assert_eq!(app.current().session.revision(), revision);
    }
    #[test]
    fn drawing_and_construction_commands_require_an_open_idle_sketch() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        let source = app.current().session.document().clone();
        for command in DrawTool::ALL
            .into_iter()
            .map(Command::Draw)
            .chain([Command::Construction])
        {
            assert!(!app.enabled(command));
            assert!(app.invoke(command, &[], Channel::CommandLine).is_err());
            assert_eq!(app.current().session.document(), &source);
        }
        app.invoke(Command::NewSketch, &["xy"], Channel::CommandLine)
            .unwrap();
        app.invoke(Command::Construction, &[], Channel::CommandLine)
            .unwrap();
        assert!(app.current().sketch.construction());
        app.invoke(
            Command::Draw(DrawTool::Circle),
            &["0", "0", "5"],
            Channel::CommandLine,
        )
        .unwrap();
        let id = app.current().sketch.selected.unwrap();
        let source = multicad_core::constraint_sketch::source::Source::read(
            app.current().session.document(),
            id,
        )
        .unwrap()
        .0;
        assert!(source.sketch.curves[0].construction);
        app.invoke(Command::FinishSketch, &[], Channel::Ui).unwrap();
        let before = app.current().session.document().clone();
        for tool in DrawTool::ALL {
            assert!(!app.enabled(Command::Draw(tool)));
            assert!(
                app.invoke(Command::Draw(tool), &[], Channel::CommandLine)
                    .is_err()
            );
        }
        assert!(
            app.invoke(Command::Construction, &[], Channel::CommandLine)
                .is_err()
        );
        assert_eq!(app.current().session.document(), &before);
    }
    fn shortcut_frame(ctx: &egui::Context, app: &mut Application, mut events: Vec<egui::Event>) {
        let releases: Vec<_> = events
            .iter()
            .filter_map(|e| {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = e
                {
                    Some(egui::Event::Key {
                        key: *key,
                        physical_key: None,
                        pressed: false,
                        repeat: false,
                        modifiers: *modifiers,
                    })
                } else {
                    None
                }
            })
            .collect();
        events.extend(releases);
        ctx.run_ui(
            egui::RawInput {
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1360., 860.),
                )),
                events,
                ..Default::default()
            },
            |ui| app.show(ui),
        )
        .drop_without_applying_deltas();
    }
    fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }
    #[test]
    fn close_project_shortcut_selects_another_project_and_returns_home() {
        let ctx = egui::Context::default();
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        let first = app.current().local_id;
        app.current_mut().session.mark_saved(0).unwrap();
        app.invoke(Command::New, &[], Channel::Ui).unwrap();
        let close = || vec![key_event(egui::Key::W, egui::Modifiers::COMMAND)];
        shortcut_frame(&ctx, &mut app, vec![]);
        shortcut_frame(&ctx, &mut app, close());
        assert_eq!(app.close_project_confirm, Some(app.current().local_id));
        assert_eq!(app.projects.len(), 2);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert!(app.close_project_confirm.is_none());
        app.current_mut().session.mark_saved(0).unwrap();
        shortcut_frame(&ctx, &mut app, close());
        assert_eq!(app.current().local_id, first);
        assert!(!app.welcome);
        shortcut_frame(&ctx, &mut app, close());
        assert!(app.welcome);
        assert_eq!(app.welcome_placeholder, Some(app.current().local_id));
        assert_ne!(app.current().local_id, first);
    }
    #[test]
    fn tab_enters_inline_sketch_fields_and_one_escape_cancels_the_creation() {
        let ctx = egui::Context::default();
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.invoke(Command::NewSketch, &["xy"], Channel::Ui)
            .unwrap();
        app.invoke(Command::Draw(DrawTool::Rectangle), &[], Channel::Ui)
            .unwrap();
        let source = app.current().session.document().clone();
        let revision = app.current().session.revision();
        let tab = app.tab;
        let rect = app.current().sketch.viewport_rect;
        shortcut_frame(&ctx, &mut app, vec![]);
        let center = app
            .current()
            .sketch
            .viewport_rect
            .or(rect)
            .expect("sketch viewport laid out")
            .center();
        // Drawing, and with it the inline fields, waits for the background
        // sketch solve. Wait for that worker instead of a fixed frame count,
        // which races on a loaded machine.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while app.current().sketch.sketch_evaluation_status()
            != crate::sketch_evaluation::EvaluationStatus::Ready
        {
            assert!(
                std::time::Instant::now() < deadline,
                "sketch solve never became ready: {:?}",
                app.current().sketch.sketch_evaluation_status()
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
            shortcut_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(center)]);
        }
        for _ in 0..3 {
            shortcut_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(center)]);
        }
        assert!(app.current().sketch.inline_fields_visible());
        // Tab enters the X field instead of switching the ribbon workspace.
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        shortcut_frame(&ctx, &mut app, vec![]);
        assert_eq!(app.tab, tab);
        assert!(ctx.text_edit_focused());
        assert!(app.current().sketch.inline_input_active());
        shortcut_frame(&ctx, &mut app, vec![egui::Event::Text("4".into())]);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        shortcut_frame(&ctx, &mut app, vec![egui::Event::Text("2".into())]);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        shortcut_frame(&ctx, &mut app, vec![]);
        assert_eq!(app.current().sketch.pending_first(), Some([4., 2.]));
        assert_eq!(app.current().session.revision(), revision);
        // One Escape in a field drops the pending rectangle; the tool stays.
        app.current_mut().sketch.focus_inline_field(true);
        shortcut_frame(&ctx, &mut app, vec![]);
        shortcut_frame(&ctx, &mut app, vec![]);
        assert!(app.current().sketch.inline_input_active());
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert_eq!(app.current().sketch.pending_first(), None);
        assert_eq!(app.current().sketch.tool, Some(DrawTool::Rectangle));
        assert_eq!(app.current().session.document(), &source);
        assert_eq!(app.current().session.revision(), revision);
    }
    #[test]
    fn tab_cycles_ribbon_workspaces_and_preserves_text_input_navigation() {
        let ctx = egui::Context::default();
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.mode = Mode::Model;
        shortcut_frame(&ctx, &mut app, vec![]);
        shortcut_frame(&ctx, &mut app, vec![]);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        assert_eq!(app.tab, 1);
        assert_eq!(app.mode, Mode::Model);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::SHIFT)],
        );
        assert_eq!(app.tab, 0);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::SHIFT)],
        );
        assert_eq!(app.tab, app.registry.workspace(Mode::Model).tabs.len() - 1);
        app.focus_command = true;
        shortcut_frame(&ctx, &mut app, vec![]);
        assert!(ctx.text_edit_focused());
        let before = app.tab;
        let camera = app.current().sketch.camera;
        shortcut_frame(
            &ctx,
            &mut app,
            vec![
                key_event(egui::Key::W, egui::Modifiers::NONE),
                egui::Event::Text("wasd".into()),
            ],
        );
        assert_eq!(app.command, "wasd");
        assert_eq!(app.current().sketch.camera, camera);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        assert_eq!(app.tab, before);
    }
    #[test]
    fn finder_escape_closes_search_without_cancelling_the_sketch_tool() {
        let ctx = egui::Context::default();
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.invoke(Command::NewSketch, &["xy"], Channel::Ui)
            .unwrap();
        app.current_mut().sketch.set_tool(DrawTool::Line).unwrap();
        shortcut_frame(&ctx, &mut app, vec![]);
        app.focus_search = true;
        shortcut_frame(&ctx, &mut app, vec![]);
        assert!(app.find_open);
        let before = app.tab;
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        assert_eq!(app.tab, before);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert!(!app.find_open);
        assert!(!ctx.text_edit_focused());
        assert_eq!(app.current().sketch.tool, Some(DrawTool::Line));
    }
    #[test]
    fn escape_closes_shell_dialogs_or_leaves_input_before_cancelling_model_interaction() {
        let ctx = egui::Context::default();
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.invoke(Command::NewSketch, &["xy"], Channel::Ui)
            .unwrap();
        app.current_mut().sketch.set_tool(DrawTool::Line).unwrap();
        shortcut_frame(&ctx, &mut app, vec![]);
        app.execute(Command::Open, &[], Channel::Ui);
        shortcut_frame(&ctx, &mut app, vec![]);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert!(app.file_action.is_none());
        assert_eq!(app.current().sketch.tool, Some(DrawTool::Line));
        assert_eq!(app.current().session.revision(), 1);
        app.history_open = true;
        shortcut_frame(&ctx, &mut app, vec![]);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert!(!app.history_open);
        assert_eq!(app.current().sketch.tool, Some(DrawTool::Line));
        app.focus_command = true;
        shortcut_frame(&ctx, &mut app, vec![]);
        assert!(ctx.text_edit_focused());
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert!(!ctx.text_edit_focused());
        assert_eq!(app.current().sketch.tool, Some(DrawTool::Line));
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert!(app.current().sketch.tool.is_none());
    }
    #[test]
    fn mode_shortcuts_use_existing_transactions_and_ignore_unavailable_tools() {
        let ctx = egui::Context::default();
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.tab = project::PARAMETERS_TAB;
        app.current_mut().editor.rows[0].name = "width".into();
        app.current_mut().editor.rows[0].expression = "600".into();
        app.current_mut().editor.ensure_blank_row();
        shortcut_frame(&ctx, &mut app, vec![]);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::E, egui::Modifiers::NONE)],
        );
        assert_eq!(app.current().session.revision(), 1);
        assert!(!app.current().editor.dirty());
        app.invoke(Command::NewSketch, &["xy"], Channel::Ui)
            .unwrap();
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::E, egui::Modifiers::NONE)],
        );
        assert_eq!(app.current().sketch.tool, Some(DrawTool::Line));
        assert_eq!(app.current().session.revision(), 2);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Q, egui::Modifiers::NONE)],
        );
        assert_eq!(app.mode, Mode::Model);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::E, egui::Modifiers::NONE)],
        );
        assert_eq!(app.current().session.revision(), 2);
        app.file_action = Some(FileAction::Open);
        let before = app.tab;
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        assert_eq!(app.tab, before);
    }
    #[test]
    fn pending_sketch_preview_disables_source_actions_until_it_is_cancelled() {
        let ctx = egui::Context::default();
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.invoke(Command::NewSketch, &["xy"], Channel::Ui)
            .unwrap();
        app.invoke(
            Command::Draw(DrawTool::Rectangle),
            &["0", "0", "80", "60"],
            Channel::Ui,
        )
        .unwrap();
        app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
        assert!(app.current().session.can_undo() && app.current().session.can_redo());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            shortcut_frame(&ctx, &mut app, vec![]);
            if app.current().sketch.sketch_evaluation_status()
                == crate::sketch_evaluation::EvaluationStatus::Ready
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Sketch preparation timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        app.current_mut().sketch.toggle_transform();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        // Undo invalidates the solved sketch. Wait for the worker to publish
        // the actual handle before sending input to it.
        let start = loop {
            let output = ctx.run_ui(
                egui::RawInput {
                    focused: true,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1360., 860.),
                    )),
                    ..Default::default()
                },
                |ui| app.show(ui),
            );
            let sketch = &app.current().sketch;
            let rect = sketch.viewport_rect.unwrap();
            let end = sketch
                .camera
                .project([62. / sketch.camera.scale, 0., 0.], rect);
            let expected = egui::pos2(end[0], end[1]);
            let handle = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle)
                    if circle.fill == egui::Color32::LIGHT_RED
                        && circle.center.distance(expected) < 0.01 =>
                {
                    Some(circle.center)
                }
                _ => None,
            });
            output.drop_without_applying_deltas();
            if let Some(handle) = handle {
                break handle;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Solved sketch transform handle did not appear"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        let before = app.current().session.document().clone();
        shortcut_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        shortcut_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(start + egui::vec2(30., 0.))],
        );
        assert!(app.current().sketch.has_pending_edits());
        for command in [
            Command::Save,
            Command::Undo,
            Command::Redo,
            Command::NewSketch,
            Command::FinishSketch,
            Command::Delete,
            Command::Draw(DrawTool::Line),
            Command::Draw(DrawTool::Rectangle),
            Command::Draw(DrawTool::Circle),
            Command::Draw(DrawTool::Arc),
            Command::Draw(DrawTool::Polyline),
            Command::Construction,
            Command::Dimension,
        ] {
            assert!(
                !app.enabled(command),
                "Pending preview left {command:?} enabled"
            );
            if matches!(command, Command::Draw(_) | Command::Construction) {
                assert!(app.invoke(command, &[], Channel::CommandLine).is_err());
            }
        }
        assert_eq!(app.current().session.document(), &before);
        assert!(app.invoke(Command::Save, &[], Channel::Ui).is_err());
        assert!(app.invoke(Command::Undo, &[], Channel::Ui).is_err());
        app.current_mut().sketch.cancel();
        assert!(app.enabled(Command::Save));
        assert!(app.enabled(Command::Undo));
        assert!(app.enabled(Command::Redo));
        assert!(
            !app.enabled(Command::NewSketch),
            "finish the open editor before creating another sketch"
        );
        assert!(app.enabled(Command::FinishSketch));
        assert_eq!(app.current().session.document(), &before);
        app.invoke(Command::FinishSketch, &[], Channel::Ui).unwrap();
        assert!(app.enabled(Command::NewSketch));
    }
    #[test]
    fn centered_search_accepts_input_without_dragging_or_changing_modes() {
        let ctx = egui::Context::default();
        crate::theme::configure(&ctx);
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        let mut frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1360., 860.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.show(ui),
            )
            .drop_without_applying_deltas();
        };
        frame(vec![]);
        frame(vec![]);
        let point = egui::pos2(680., 20.);
        for pressed in [true, false] {
            frame(vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        frame(vec![egui::Event::Text("model".into())]);
        assert_eq!(app.find, "model");
        assert!(app.find_open);
        assert_eq!(app.mode, Mode::Parameters);
    }
    #[test]
    fn finder_keyboard_runs_enabled_results_and_restores_viewport_focus() {
        let ctx = egui::Context::default();
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        let original = app.current().session.document().id();
        shortcut_frame(&ctx, &mut app, vec![]);
        app.focus_search = true;
        shortcut_frame(&ctx, &mut app, vec![]);
        shortcut_frame(&ctx, &mut app, vec![egui::Event::Text("  MODEL  ".into())]);
        assert!(app.find_open);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        assert_eq!(app.mode, Mode::Model);
        assert!(!app.find_open);
        assert!(!ctx.text_edit_focused());
        assert_eq!(app.current().session.document().id(), original);

        app.find.clear();
        app.focus_search = true;
        shortcut_frame(&ctx, &mut app, vec![]);
        shortcut_frame(&ctx, &mut app, vec![egui::Event::Text("new".into())]);
        assert_eq!(app.find_index, 0);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::ArrowDown, egui::Modifiers::NONE)],
        );
        assert_eq!(app.find_index, 1);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::ArrowUp, egui::Modifiers::NONE)],
        );
        assert_eq!(app.find_index, 0);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::ArrowUp, egui::Modifiers::NONE)],
        );
        let available: Vec<_> = app
            .registry
            .search("new")
            .into_iter()
            .filter(|tool| app.enabled(tool.action))
            .map(|tool| tool.action)
            .collect();
        assert_eq!(app.find_index, available.len() - 1);
        let sketch_index = available
            .iter()
            .position(|action| *action == Command::NewSketch)
            .unwrap();
        while app.find_index != sketch_index {
            shortcut_frame(
                &ctx,
                &mut app,
                vec![key_event(egui::Key::ArrowDown, egui::Modifiers::NONE)],
            );
        }
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        assert_eq!(app.mode, Mode::Sketch);
        assert!(app.current().sketch.picking);
        assert!(!app.find_open);
        assert_eq!(app.current().session.revision(), 0);
    }
    #[test]
    fn finder_keeps_unavailable_tools_disabled_for_enter_and_handles_no_matches() {
        let ctx = egui::Context::default();
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        shortcut_frame(&ctx, &mut app, vec![]);
        app.focus_search = true;
        app.find = "extrude".into();
        shortcut_frame(&ctx, &mut app, vec![]);
        for key in [egui::Key::ArrowDown, egui::Key::Enter] {
            shortcut_frame(&ctx, &mut app, vec![key_event(key, egui::Modifiers::NONE)]);
        }
        assert!(app.find_open);
        assert!(!app.message_error);
        assert_eq!(app.mode, Mode::Parameters);
        assert_eq!(app.current().session.revision(), 0);
        app.find = "no-such-tool".into();
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        assert!(app.find_open);
        assert_eq!(app.find_index, 0);
        assert_eq!(app.current().session.revision(), 0);
    }
    #[test]
    fn parameter_finder_action_and_typed_command_preserve_the_draft() {
        let mut h = super::ui_harness::Harness::new(Document::new("Parameter command").unwrap());
        h.app.current_mut().editor.rows[0].name = "width".into();
        let document = h.app.current().session.document().clone();
        let revision = h.revision();

        h.app.execute(Command::Parameter, &[], Channel::Ui);
        assert_eq!(h.app.mode, Mode::Parameters);
        assert!(!h.app.message_error);
        assert_eq!(h.app.current().editor.rows[0].name, "width");
        assert_eq!(h.revision(), revision);

        h.app.mode = Mode::Model;
        h.key(egui::Key::Backtick);
        assert!(h.ctx.text_edit_focused());
        h.frame(vec![egui::Event::Text("param".into())]);
        assert_eq!(h.app.command, "param");
        h.key(egui::Key::Enter);
        assert_eq!(h.app.mode, Mode::Parameters);
        assert_eq!(h.app.tab, project::PARAMETERS_TAB);
        let record = h.app.command_log.back().unwrap();
        assert_eq!(record.input, "param");
        assert_eq!(record.channel, Channel::CommandLine);
        assert!(!record.error, "{}", record.result);
        assert_eq!(h.app.current().editor.rows[0].name, "width");
        assert_eq!(h.revision(), revision);
        assert_eq!(h.app.current().session.document(), &document);

        h.app.mode = Mode::Model;
        assert_eq!(
            h.app.invoke(Command::Parameter, &[], Channel::Mcp),
            Err("Usage: param <name> <unit> <expression>".into())
        );
        assert_eq!(h.app.mode, Mode::Model);
        assert_eq!(h.app.current().editor.rows[0].name, "width");
        assert_eq!(h.revision(), revision);
    }
    #[test]
    fn right_end_of_command_bar_still_accepts_text_under_status_overlay() {
        let ctx = egui::Context::default();
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        let mut frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1360., 860.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.show(ui),
            )
            .drop_without_applying_deltas();
        };
        frame(vec![]);
        frame(vec![]);
        let p = egui::pos2(1290., 842.);
        for pressed in [true, false] {
            frame(vec![
                egui::Event::PointerMoved(p),
                egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        frame(vec![egui::Event::Text("rect".into())]);
        assert_eq!(app.command, "rect");
    }
    #[test]
    fn command_history_keeps_manual_inputs_results_and_error_severity() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.submit_line("param height mm 120".into());
        app.submit_line("param width mm =600 - $height".into());
        assert!(!app.message_error);
        assert_eq!(app.command_log.len(), 2);
        app.submit_line("not-a-command".into());
        assert!(app.message_error);
        assert!(app.command_log.back().unwrap().error);
        assert_eq!(app.command_log.back().unwrap().input, "not-a-command");
        app.submit_line("params".into());
        assert!(!app.message_error);
        for _ in 0..110 {
            app.submit_line("params".into());
        }
        assert_eq!(app.command_log.len(), 100);
    }
    #[test]
    fn save_dialog_stays_bound_to_document_and_rejects_unapplied_drafts() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.invoke(Command::Save, &[], Channel::Ui).unwrap();
        app.invoke(Command::New, &[], Channel::Ui).unwrap();
        assert!(app.save_to(PathBuf::from("wrong-document.json")).is_err());
        assert!(app.current().path.is_none());
        app.active = 0;
        app.current_mut().editor.rows[0].name = "unfinished".into();
        assert!(app.save_to(PathBuf::from("draft.json")).is_err());
        assert!(app.current().path.is_none());
    }
    #[test]
    fn successful_file_retry_clears_error_status_and_keeps_failed_attempts_source_neutral() {
        struct RetryStorage;
        impl DocumentStorage for RetryStorage {
            fn load(&mut self, path: &Path) -> Result<Document, String> {
                if path == Path::new("missing.json") {
                    Err("No file".into())
                } else {
                    Document::new("Recovered source").map_err(|e| e.to_string())
                }
            }
            fn open_project(
                &mut self,
                path: &Path,
            ) -> Result<crate::storage::LoadedProject, crate::storage::StorageError> {
                let doc = self
                    .load(path)
                    .map_err(crate::storage::StorageError::Message)?;
                Ok(crate::storage::LoadedProject {
                    file: ProjectFile::new(doc).unwrap(),
                    stamp: Some(FileStamp {
                        manifest: multicad_core::project_file::ContentHash::of(b"retry"),
                        length: 2,
                    }),
                    diagnostics: vec![],
                })
            }
            fn save_project(
                &mut self,
                path: &Path,
                doc: &ProjectFile,
                _: crate::storage::SaveMode,
            ) -> Result<crate::storage::SavedProject, crate::storage::StorageError> {
                self.save(path, &doc.document)
                    .map_err(crate::storage::StorageError::Message)?;
                Ok(crate::storage::SavedProject {
                    stamp: FileStamp {
                        manifest: multicad_core::project_file::ContentHash::of(b"saved"),
                        length: 3,
                    },
                    warnings: vec![],
                })
            }
            fn save(&mut self, path: &Path, _: &Document) -> Result<(), String> {
                if path == Path::new("denied.json") {
                    Err("Write denied".into())
                } else {
                    Ok(())
                }
            }
        }
        let mut app = Application::new(Box::new(RetryStorage)).unwrap();
        let original = app.current().session.document().clone();
        app.execute(Command::Open, &[], Channel::Ui);
        app.file_path = "missing.json".into();
        app.complete_file_action();
        wait_files(&mut app);
        assert!(app.message_error);
        assert!(app.file_action.is_some());
        assert_eq!(app.current().session.document(), &original);
        app.file_path = "valid.json".into();
        app.complete_file_action();
        wait_files(&mut app);
        assert!(!app.message_error);
        assert_eq!(app.message, "Project opened");
        assert!(app.file_action.is_none());
        assert_eq!(app.projects.len(), 2);
        assert_eq!(app.current().session.document().name(), "Recovered source");
        let loaded = app.current().session.document().id();
        app.message_error = true;
        app.load_path(PathBuf::from("valid.json")).unwrap();
        assert!(!app.message_error);
        assert_eq!(app.projects.len(), 2);
        assert_eq!(app.current().session.document().id(), loaded);

        app.execute(Command::New, &[], Channel::Ui);
        app.execute(Command::Save, &[], Channel::Ui);
        app.file_path = "denied.json".into();
        let original = app.current().session.document().clone();
        app.complete_file_action();
        wait_files(&mut app);
        assert!(app.message_error);
        assert!(app.file_action.is_some());
        assert!(app.current().path.is_none());
        assert_eq!(app.current().session.document(), &original);
        app.file_path = "saved.json".into();
        app.complete_file_action();
        wait_files(&mut app);
        assert!(!app.message_error);
        assert_eq!(app.message, "Project saved atomically");
        assert!(app.file_action.is_none());
        assert!(app.file_document.is_none());
        assert_eq!(app.current().path.as_deref(), Some(Path::new("saved.json")));
    }
    #[test]
    fn native_parameter_editor_and_ribbon_render_without_modeling_sidebars() {
        let ctx = egui::Context::default();
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1360.0, 860.0),
                )),
                ..Default::default()
            },
            |ui| app.show(ui),
        )
        .drop_without_applying_deltas();
        assert_eq!(app.mode, Mode::Parameters);
        assert_eq!(app.current().editor.rows.len(), 1);
        app.example().unwrap();
        assert_eq!(app.current().session.parameters().values.len(), 4);
    }
    #[test]
    fn a_unit_only_parameter_draft_survives_commands_and_document_switches() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.current_mut().editor.rows[0].unit = "cm".into();
        let original = app.current().session.document().clone();
        assert!(app.current().editor.dirty());
        assert!(app.invoke(Command::Save, &[], Channel::Ui).is_err());
        app.invoke(Command::Mode(Mode::Model), &[], Channel::Ui)
            .unwrap();
        assert_eq!(app.current().editor.rows[0].unit, "cm");
        app.invoke(Command::New, &[], Channel::Ui).unwrap();
        assert_eq!(app.projects.len(), 2);
        assert!(!app.current().editor.dirty());
        app.activate_project(0);
        assert_eq!(app.current().editor.rows[0].unit, "cm");
        assert!(app.current().editor.dirty());
        assert_eq!(app.current().session.document(), &original);
        app.invoke(Command::Mode(Mode::Parameters), &[], Channel::Ui)
            .unwrap();
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        assert_eq!(app.current().editor.rows[0].unit, "mm");
        assert!(!app.current().editor.dirty());
    }
    #[test]
    fn parameter_apply_requires_a_current_valid_table_preview() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        let p = app.current_mut();
        p.editor.rows[0].name = "width".into();
        p.editor.rows[0].expression = "=1 < = 2".into();
        p.editor.refresh_preview(&p.session);
        assert!(!app.enabled(Command::Apply));
        assert!(app.enabled(Command::Discard));
        let p = app.current_mut();
        p.editor.rows[0].expression = "600".into();
        p.editor.refresh_preview(&p.session);
        assert!(app.enabled(Command::Apply));
        app.current_mut()
            .session
            .apply(Request {
                expected_revision: 0,
                actor: Actor::local(Channel::Mcp),
                label: "External document edit".into(),
                edits: vec![Mutation::RenameDocument("Changed".into())],
            })
            .unwrap();
        assert!(!app.enabled(Command::Apply));
        assert!(app.enabled(Command::Discard));
    }
    #[test]
    fn accessible_mode_targets_keep_their_full_hit_area_at_standard_and_retina_density() {
        fn frame(
            ctx: &egui::Context,
            app: &mut Application,
            density: f32,
            events: Vec<egui::Event>,
        ) -> egui::FullOutput {
            let mut input = egui::RawInput {
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1360., 860.),
                )),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(density);
            ctx.run_ui(input, |ui| app.show(ui))
        }
        for density in [1., 2.] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            crate::theme::configure(&ctx);
            let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
            let source = app.current().session.document().clone();
            frame(&ctx, &mut app, density, vec![]).drop_without_applying_deltas();
            let output = frame(&ctx, &mut app, density, vec![]);
            assert_eq!(output.pixels_per_point, density);
            let tree = output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("Accessible shell tree missing");
            let targets: Vec<_> = Mode::ALL
                .into_iter()
                .map(|mode| {
                    let bounds = tree
                        .nodes
                        .iter()
                        .find(|(_, node)| node.label() == Some(mode.title()))
                        .and_then(|(_, node)| node.bounds())
                        .expect("Mode needs an accessible name and bounds");
                    assert!(bounds.y1 - bounds.y0 >= 30.);
                    (
                        mode,
                        egui::Rect::from_min_max(
                            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                        ),
                    )
                })
                .collect();
            output.drop_without_applying_deltas();
            for (mode, rect) in targets {
                for p in [
                    rect.center(),
                    rect.left_top() + egui::vec2(2., 2.),
                    rect.right_bottom() - egui::vec2(2., 2.),
                ] {
                    for pressed in [true, false] {
                        frame(
                            &ctx,
                            &mut app,
                            density,
                            vec![
                                egui::Event::PointerMoved(p),
                                egui::Event::PointerButton {
                                    pos: p,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: egui::Modifiers::NONE,
                                },
                            ],
                        )
                        .drop_without_applying_deltas();
                    }
                    assert_eq!(
                        app.mode, mode,
                        "Mode target was not fully clickable at {density}x: {mode:?}"
                    );
                }
            }
            assert_eq!(app.current().session.document(), &source);
        }
    }
    #[test]
    fn sketch_edit_workspace_is_hidden_until_open_and_tab_navigation_skips_it() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.mode = Mode::Sketch;
        app.tab = 1;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let output = ctx.run_ui(egui::RawInput::default(), |ui| app.ribbon(ui));
        let tree = output.platform_output.accesskit_update.as_ref().unwrap();
        assert!(
            !tree
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Edit"))
        );
        output.drop_without_applying_deltas();
        assert_eq!(app.tab, 0);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        assert_eq!(
            app.registry.workspace(Mode::Sketch).tabs[app.tab].title,
            "Room"
        );
        app.invoke(Command::NewSketch, &["xy"], Channel::Ui)
            .unwrap();
        app.tab = 0;
        shortcut_frame(&ctx, &mut app, vec![]);
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        assert_eq!(
            app.registry.workspace(Mode::Sketch).tabs[app.tab].title,
            "Edit"
        );

        app.tab = 0;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1360., 860.),
                )),
                ..Default::default()
            },
            |ui| app.show(ui),
        );
        let tree = output.platform_output.accesskit_update.as_ref().unwrap();
        let circle = tree
            .nodes
            .iter()
            .find_map(|(id, node)| (node.label() == Some("Circle")).then_some(*id))
            .unwrap();
        output.drop_without_applying_deltas();
        shortcut_frame(
            &ctx,
            &mut app,
            vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Focus,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: circle,
                    data: None,
                },
            )],
        );
        assert!(crate::ribbon_ui::sketch_split_focused(&ctx));
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        assert_eq!(app.tab, 0);
        assert!(crate::ribbon_ui::sketch_split_focused(&ctx));
        shortcut_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Space, egui::Modifiers::NONE)],
        );
        assert!(egui::Popup::is_any_open(&ctx));
    }
    #[test]
    fn operation_commands_reject_unavailable_context_and_unsupported_cli_arguments() {
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        let before = app.current().session.document().clone();
        for operation in crate::sketch_operations::OperationTool::ALL {
            let command = Command::SketchOperation(operation);
            assert!(!app.enabled(command));
            assert!(app.invoke(command, &[], Channel::Ui).is_err());
            assert!(
                app.invoke(command, &["10", "20"], Channel::CommandLine)
                    .unwrap_err()
                    .starts_with("Usage:")
            );
        }
        assert_eq!(app.current().session.document(), &before);
        assert_eq!(app.current().session.revision(), 0);
    }
    #[test]
    fn modeling_factory_is_explicit_and_extrusion_without_current_profiles_is_source_neutral() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        struct NoModel;
        impl crate::viewport::SceneBackend for NoModel {
            fn request(
                &mut self,
                _: &Document,
                _: crate::viewport::SceneStamp,
            ) -> Result<(), String> {
                Err("No native geometry in this test".into())
            }
            fn poll(&mut self) -> Option<crate::viewport::SceneReply> {
                None
            }
        }
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        let command = Command::Modeling(crate::modeling::ModelingTool::Extrude);
        let before = app.current().session.document().clone();
        let calls = Arc::new(AtomicUsize::new(0));
        let factory_calls = calls.clone();
        let factory: crate::viewport::BackendFactory = Arc::new(move || {
            factory_calls.fetch_add(1, Ordering::SeqCst);
            Box::new(NoModel)
        });
        app.set_scene_backends(factory.clone());
        assert!(
            !app.current().sketch.has_model_backend(),
            "Canonical providers alone never enable native modeling"
        );
        app.set_model_backends(factory);
        assert!(app.current().sketch.has_model_backend());
        assert!(app.current().sketch.has_assembly_backend());
        assert!(app.current().sketch.has_transfer_backend());
        assert!(app.current().sketch.has_symbol_backend());
        assert!(app.current().sketch.material_library().has_backend());
        assert_eq!(
            calls.load(Ordering::SeqCst),
            7,
            "Canonical display, modeling, materials, assembly, transfer, symbol candidates and reference recovery need separate workers"
        );
        app.mode = Mode::Model;
        for command in [
            command,
            Command::Modeling(crate::modeling::ModelingTool::Scale),
        ] {
            assert!(app.enabled(command));
            app.invoke(command, &[], Channel::Ui).unwrap();
            if command == Command::Modeling(crate::modeling::ModelingTool::Extrude) {
                // CAD-400: tool-first Extrude opens its form at once.
                assert!(app.current().sketch.model_active());
            } else {
                assert!(app.current().sketch.awaiting_model_targets());
            }
            assert!(!app.enabled(Command::Parameter));
            app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        }
        assert!(
            app.invoke(command, &["100"], Channel::CommandLine)
                .unwrap_err()
                .starts_with("Usage:")
        );
        assert_eq!(app.current().session.document(), &before);
        assert_eq!(app.current().session.revision(), 0);
        for tool in crate::assembly::AssemblyTool::ALL {
            let command = Command::Assembly(tool);
            assert!(app.enabled(command));
            app.invoke(command, &[], Channel::CommandLine).unwrap();
            if tool == crate::assembly::AssemblyTool::Motion {
                assert!(!app.current().sketch.model_active());
                assert_eq!(app.mode, Mode::Motion);
                assert_eq!(app.current().session.document(), &before);
                continue;
            }
            assert!(
                app.current().sketch.model_active() || app.current().sketch.hierarchy_tool_active()
            );
            assert_eq!(
                app.current().sketch.has_pending_edits(),
                tool.authoring() && tool != crate::assembly::AssemblyTool::Place
            );
            if tool != crate::assembly::AssemblyTool::Place {
                assert!(!app.enabled(Command::Parameter));
            }
            app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
            assert_eq!(app.current().session.document(), &before);
        }
        app.invoke(Command::Mode(Mode::Model), &[], Channel::Ui)
            .unwrap();
        assert!(
            app.enabled(Command::Transfer),
            "Transfer is available before selecting its source or targets"
        );
        app.invoke(Command::Transfer, &[], Channel::CommandLine)
            .unwrap();
        assert_eq!(
            app.registry.workspace(Mode::Model).tabs[app.tab].title,
            "Relations"
        );
        assert!(app.current().sketch.model_active());
        assert!(app.current().sketch.has_pending_edits());
        assert!(!app.enabled(Command::Parameter));
        assert!(!app.enabled(Command::NewSketch));
        assert!(!app.enabled(Command::Apply));
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        assert_eq!(app.current().session.document(), &before);
        assert!(
            app.invoke(Command::Transfer, &["unexpected"], Channel::CommandLine)
                .is_err()
        );
        app.invoke(Command::New, &[], Channel::Ui).unwrap();
        let context = egui::Context::default();
        shortcut_frame(&context, &mut app, vec![]);
        assert!(app.current().sketch.has_model_backend());
        assert!(app.current().sketch.has_assembly_backend());
        assert!(app.current().sketch.has_transfer_backend());
        assert!(app.projects[0].scene.has_backend());
        assert!(app.current().scene.has_backend());
        assert!(app.current().sketch.has_symbol_backend());
        assert_eq!(calls.load(Ordering::SeqCst), 14);
    }
    #[test]
    fn primitive_starts_without_sketch_and_inspector_cancel_updates_status_without_editing_source()
    {
        struct Backend;
        impl crate::viewport::SceneBackend for Backend {
            fn request(
                &mut self,
                _: &Document,
                _: crate::viewport::SceneStamp,
            ) -> Result<(), String> {
                Ok(())
            }
            fn poll(&mut self) -> Option<crate::viewport::SceneReply> {
                None
            }
        }
        let mut app = Application::new(Box::new(MemoryStorage)).unwrap();
        app.set_model_backends(std::sync::Arc::new(|| Box::new(Backend)));
        app.mode = Mode::Model;
        let before = app.current().session.document().clone();
        let command = Command::Modeling(crate::modeling::ModelingTool::Box);
        assert!(app.enabled(command));
        app.invoke(command, &[], Channel::Ui).unwrap();
        assert!(app.current().sketch.model_active());
        assert!(!app.current().sketch.editing);
        assert!(!app.enabled(Command::Save));
        assert!(!app.enabled(Command::Mode(Mode::Parameters)));
        assert!(
            app.invoke(Command::Mode(Mode::Parameters), &[], Channel::Ui)
                .is_err()
        );
        assert!(app.invoke(Command::Apply, &[], Channel::Ui).is_err());
        let context = egui::Context::default();
        context.enable_accesskit();
        let frame = |app: &mut Application, events| {
            context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400., 1100.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.show(ui),
            )
        };
        frame(&mut app, vec![]).drop_without_applying_deltas();
        let output = frame(&mut app, vec![]);
        let bounds = output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Cancel"))
            .and_then(|(_, node)| node.bounds())
            .expect("Active model form needs a Cancel button");
        let pointer = egui::Pos2::new(
            ((bounds.x0 + bounds.x1) / 2.) as f32,
            ((bounds.y0 + bounds.y1) / 2.) as f32,
        );
        output.drop_without_applying_deltas();
        for pressed in [true, false] {
            frame(
                &mut app,
                vec![
                    egui::Event::PointerMoved(pointer),
                    egui::Event::PointerButton {
                        pos: pointer,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
        assert!(!app.current().sketch.model_active());
        assert_eq!(app.message, "Modeling cancelled · document unchanged");
        assert!(!app.message_error);
        assert_eq!(app.current().session.document(), &before);
        assert_eq!(app.current().session.revision(), 0);
    }
    #[test]
    fn boolean_command_requires_current_canonical_publication_even_when_geometry_ids_stay_the_same()
    {
        use crate::viewport::{
            Geometry, Instance, Scene, SceneBackend, SceneReply, SceneStamp, Transform,
        };
        use multicad_core::model::{self, PrimitiveFrame, PrimitiveParameters, PrimitiveRequest};
        use std::sync::{Arc, Mutex};
        #[derive(Default)]
        struct State {
            stamp: Option<SceneStamp>,
            reply: Option<SceneReply>,
        }
        struct Backend(Arc<Mutex<State>>);
        impl SceneBackend for Backend {
            fn request(&mut self, _: &Document, stamp: SceneStamp) -> Result<(), String> {
                self.0.lock().unwrap().stamp = Some(stamp);
                Ok(())
            }
            fn poll(&mut self) -> Option<SceneReply> {
                self.0.lock().unwrap().reply.take()
            }
        }
        let mut session = Session::new(Document::new("Current body gate").unwrap()).unwrap();
        let mut bodies = vec![];
        for index in 0..2 {
            let request = PrimitiveRequest::new(
                format!("Body {index}"),
                PrimitiveParameters::Box {
                    size: [model::length(30.), model::length(20.), model::length(10.)],
                    frame: PrimitiveFrame::default(),
                },
            );
            let prepared = model::prepare_primitive(
                &session,
                session.revision(),
                Actor::local(Channel::Ui),
                &request,
            )
            .unwrap();
            bodies.extend(prepared.outputs.clone());
            session.commit(prepared.prepared).unwrap();
        }
        let mut app =
            Application::with_document(Box::new(MemoryStorage), session.document().clone())
                .unwrap();
        app.mode = Mode::Model;
        let state = Arc::new(Mutex::new(State::default()));
        let canonical = state.clone();
        app.set_scene_backends(Arc::new(move || Box::new(Backend(canonical.clone()))));
        app.set_model_backends(Arc::new(|| {
            Box::new(Backend(Arc::new(Mutex::new(State::default()))))
        }));
        let command = Command::Modeling(crate::modeling::ModelingTool::Boolean);
        assert!(app.enabled(command));
        {
            let project = app.current_mut();
            project
                .scene
                .tick(project.session.document(), project.session.revision());
        }
        let stamp = state.lock().unwrap().stamp.unwrap();
        // Display-only meshes test publication gating, not native solid validity.
        let geometries = bodies
            .iter()
            .map(|body| {
                Arc::new(
                    Geometry::new(
                        body.feature,
                        vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                        vec![0, 1, 2],
                        vec![0],
                        vec![].into(),
                    )
                    .unwrap(),
                )
            })
            .collect();
        let instances = bodies
            .iter()
            .map(|body| Instance {
                id: body.body,
                geometry: body.feature,
                transform: Transform::default(),
                color: [150, 160, 170, 255],
            })
            .collect();
        state.lock().unwrap().reply = Some(SceneReply {
            stamp,
            result: Ok(Arc::new(Scene::new(stamp, geometries, instances).unwrap())),
        });
        {
            let project = app.current_mut();
            project
                .scene
                .tick(project.session.document(), project.session.revision());
        }
        assert!(app.enabled(command));
        let before = app.current().session.document().clone();
        app.invoke(command, &[], Channel::Ui).unwrap();
        assert!(app.current().sketch.awaiting_model_targets());
        assert!(
            !app.current()
                .sketch
                .model_can_apply(&app.current().session, &app.current().resources)
        );
        assert_eq!(app.current().session.document(), &before);
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        // Ribbon Boolean menu entries dispatch the same tool with a preset
        // operation; cancelling leaves the canonical source unchanged.
        for (id, _, operation, _) in crate::registry::BOOLEAN_OPERATIONS {
            let entry = app.registry.tool(id).unwrap().action;
            assert_eq!(entry, Command::BooleanOperation(operation));
            assert!(app.enabled(entry));
            app.invoke(entry, &[], Channel::Ui).unwrap();
            assert_eq!(app.current().sketch.boolean_preset(), Some(operation));
            assert!(app.current().sketch.awaiting_model_targets());
            app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
            assert!(!app.current().sketch.awaiting_model_targets());
            assert_eq!(app.current().session.document(), &before);
        }
        app.invoke(command, &[], Channel::Ui).unwrap();
        assert_eq!(app.current().sketch.boolean_preset(), None);
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        let split = Command::Modeling(crate::modeling::ModelingTool::Split);
        assert!(
            app.enabled(split),
            "A missing target or current scene must not hide a supported tool"
        );
        let visible = app.current().scene.visible().unwrap().clone();
        {
            let project = app.current_mut();
            project.scene.retry();
            project
                .scene
                .tick(project.session.document(), project.session.revision());
        }
        let stamp = state.lock().unwrap().stamp.unwrap();
        let bound = Scene::new(
            stamp,
            visible.geometries().values().cloned().collect(),
            visible.instances().to_vec(),
        )
        .unwrap()
        .with_model_evaluation(Arc::new(model::ModelEvaluationInfo {
            screw_connection_checks: vec![],
            source_hash: multicad_core::project_file::ContentHash::document(
                app.current().session.document(),
            )
            .unwrap(),
            consumed_bodies: Default::default(),
            cut_targets: vec![],
        }))
        .unwrap();
        state.lock().unwrap().reply = Some(SceneReply {
            stamp,
            result: Ok(Arc::new(bound)),
        });
        {
            let project = app.current_mut();
            project
                .scene
                .tick(project.session.document(), project.session.revision());
        }
        assert!(app.enabled(split));
        app.invoke(split, &[], Channel::Ui).unwrap();
        assert!(!app.current().sketch.awaiting_model_targets());
        assert!(
            app.current().sketch.model_active(),
            "Split exposes both input fields immediately"
        );
        assert!(
            !app.current()
                .sketch
                .model_can_apply(&app.current().session, &app.current().resources)
        );
        assert_eq!(app.current().session.document(), &before);
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        let project = app.current_mut();
        let mut body = project
            .session
            .document()
            .get(bodies[0].body)
            .unwrap()
            .clone();
        body.name = "Renamed, unchanged geometry producer".into();
        project
            .session
            .apply(Request {
                expected_revision: project.session.revision(),
                actor: Actor::local(Channel::Ui),
                label: "Rename body".into(),
                edits: vec![Mutation::Replace(body)],
            })
            .unwrap();
        assert!(app.enabled(command));
        app.invoke(command, &[], Channel::Ui).unwrap();
        assert!(app.current().sketch.awaiting_model_targets());
        assert!(
            !app.current()
                .sketch
                .model_can_apply(&app.current().session, &app.current().resources)
        );
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        assert!(app.enabled(split));
    }
}

#[cfg(test)]
mod export_tests;

#[cfg(test)]
mod measurement_tests;

#[cfg(test)]
mod modal_input_tests {
    use super::*;
    #[test]
    fn native_close_request_blocks_a_workspace_click_released_on_its_first_confirmation_frame() {
        struct Storage;
        impl DocumentStorage for Storage {
            fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
                Ok(())
            }
            fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
                Err("unused".into())
            }
        }
        let mut app = Application::new(Box::new(Storage)).unwrap();
        app.pending_files.clear();
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1360., 860.));
        let input = || egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        for _ in 0..4 {
            ctx.run_ui(input(), |ui| app.show(ui))
                .drop_without_applying_deltas();
        }
        let output = ctx.run_ui(input(), |ui| app.show(ui));
        let model = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Model" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("Model tab");
        output.drop_without_applying_deltas();
        let mut press = input();
        press.events = vec![
            egui::Event::PointerMoved(model),
            egui::Event::PointerButton {
                pos: model,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            },
        ];
        ctx.run_ui(press, |ui| app.show(ui))
            .drop_without_applying_deltas();
        let mut release = input();
        release.events = vec![egui::Event::PointerButton {
            pos: model,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }];
        release
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        ctx.run_ui(release, |ui| app.show(ui))
            .drop_without_applying_deltas();
        assert!(app.close_confirm);
        assert_eq!(
            app.mode,
            Mode::Parameters,
            "Native Close must acquire input before the workspace header processes a pending click"
        );
        assert_eq!(app.projects.len(), 1);
        assert_eq!(app.current().session.revision(), 0);
    }
}

#[cfg(test)]
mod ribbon_layout_tests {
    use super::*;
    struct Storage;
    impl DocumentStorage for Storage {
        fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
            Ok(())
        }
        fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
            Err("unused".into())
        }
    }
    #[test]
    fn returning_from_empty_workspace_keeps_tools_painted_inside_the_ribbon() {
        let mut app = Application::new(Box::new(Storage)).unwrap();
        app.pending_files.clear();
        app.mode = Mode::Model;
        let ctx = egui::Context::default();
        let frame = |app: &mut Application| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1360., 860.),
                    )),
                    ..Default::default()
                },
                |ui| app.show(ui),
            );
            output.textures_delta.clear();
            output
        };
        for tab in [0, 0, 1, 1, 0, 0, 1, 0, 0] {
            app.tab = tab;
            let output = frame(&mut app);
            if tab == 0 {
                let painted: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == "Extrude" => {
                            Some((text.pos, text.galley.size(), shape.clip_rect))
                        }
                        _ => None,
                    })
                    .collect();
                assert!(!painted.is_empty(), "Extrude text must be painted");
                assert!(
                    painted
                        .iter()
                        .any(|(pos, size, clip)| clip.contains(*pos + *size * 0.5)),
                    "Tool text escaped its ribbon clip: {painted:?}"
                );
            }
            output.drop_without_applying_deltas();
        }
    }
}

#[cfg(test)]
#[path = "application/boolean_ux_tests.rs"]
mod boolean_ux_tests;
#[cfg(test)]
#[path = "application/drawing_flow_tests.rs"]
mod drawing_flow_tests;

#[cfg(test)]
mod delete_selection_tests;
#[cfg(test)]
#[path = "application/frame_tests.rs"]
mod frame_tests;
#[cfg(test)]
#[path = "application/gear_placement_tests.rs"]
mod gear_placement_tests;
#[cfg(test)]
#[path = "application/gizmo_orientation_tests.rs"]
mod gizmo_orientation_tests;
#[cfg(test)]
#[path = "application/inspector_tests.rs"]
mod inspector_tests;
#[cfg(test)]
#[path = "application/loft_profile_pick_tests.rs"]
mod loft_profile_pick_tests;
#[cfg(test)]
#[path = "application/model_tool_lifecycle_tests.rs"]
mod model_tool_lifecycle_tests;
#[cfg(test)]
#[path = "application/move_copy_tests.rs"]
mod move_copy_tests;
#[cfg(test)]
#[path = "application/numeric_field_tests.rs"]
mod numeric_field_tests;
#[cfg(test)]
#[path = "application/panel_edge_snap_tests.rs"]
mod panel_edge_snap_tests;
#[cfg(test)]
#[path = "application/panel_placement_tests.rs"]
mod panel_placement_tests;

#[cfg(test)]
#[path = "application/command_line_tests.rs"]
mod command_line_tests;
#[cfg(test)]
mod paneling_tests;
#[cfg(test)]
#[path = "application/planting_tests.rs"]
mod planting_tests;
#[cfg(test)]
mod prerequisite_tests;
#[cfg(test)]
#[path = "application/ribbon_fit_tests.rs"]
mod ribbon_fit_tests;
#[cfg(test)]
#[path = "application/shortcut_tests.rs"]
mod shortcut_tests;
#[cfg(test)]
#[path = "application/sketch_corner_tests.rs"]
mod sketch_corner_tests;
#[cfg(test)]
#[path = "application/sketch_select_tests.rs"]
mod sketch_select_tests;
#[cfg(test)]
#[path = "application/thread_receiving_pick_tests.rs"]
mod thread_receiving_pick_tests;
#[cfg(test)]
#[path = "application/tool_enter_tests.rs"]
mod tool_enter_tests;
#[cfg(test)]
#[path = "application/tool_lifecycle_tests.rs"]
mod tool_lifecycle_tests;
#[cfg(test)]
#[path = "application/tool_search_tests.rs"]
mod tool_search_tests;
#[cfg(test)]
#[path = "application/ui_harness.rs"]
mod ui_harness;
#[cfg(test)]
#[path = "application/wood_box_tests.rs"]
mod wood_box_tests;
#[cfg(test)]
#[path = "application/workbench_tests.rs"]
mod workbench_tests;
#[cfg(test)]
mod workspace_empty_tests;
/// Workspace tab strip: 30 pt tabs with 3 pt frame margins.
const RIBBON_TAB_STRIP: f32 = 36.0;
const RIBBON_BOTTOM_PAD: f32 = 2.0;
#[cfg(test)]
#[path = "application/model_add_sketch_tests.rs"]
mod model_add_sketch_tests;
#[cfg(test)]
#[path = "application/open_fit_tests.rs"]
mod open_fit_tests;
#[cfg(test)]
#[path = "application/opening_tree_tests.rs"]
mod opening_tree_tests;
#[cfg(test)]
#[path = "application/view_roll_tests.rs"]
mod view_roll_tests;
#[cfg(test)]
#[path = "application/viewport_focus_tests.rs"]
mod viewport_focus_tests;
#[cfg(test)]
#[path = "application/viewport_pane_tests.rs"]
mod viewport_pane_tests;

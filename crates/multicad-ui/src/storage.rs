//! Pluggable project storage and nonblocking file jobs. Geometry providers never
//! receive file-system handles, and file jobs never mutate the live Session.
use multicad_core::{
    document::{Document, EntityId},
    project_file::{ContentHash, ProjectFile, RecoveryInfo},
};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    pub manifest: ContentHash,
    pub length: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveMode {
    Create,
    Replace(FileStamp),
}
#[derive(Clone, Debug)]
pub struct SavedProject {
    pub stamp: FileStamp,
    pub warnings: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct LoadedProject {
    pub file: ProjectFile,
    pub stamp: Option<FileStamp>,
    pub diagnostics: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct RecoveryEntry {
    pub info: RecoveryInfo,
    pub document: EntityId,
    pub name: String,
}
#[derive(Clone, Debug, Default)]
pub struct RecoveryListing {
    pub entries: Vec<RecoveryEntry>,
    pub diagnostics: Vec<String>,
}
#[derive(Clone, Debug)]
pub enum StorageError {
    Message(String),
    AlreadyExists(FileStamp),
    Changed,
}
impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message(message)=>f.write_str(message),
            Self::AlreadyExists(_)=>f.write_str("A project already exists at that path. Confirm replacement or choose another path."),
            Self::Changed=>f.write_str("The file changed outside this document. Use Save As to preserve both versions."),
        }
    }
}
impl From<String> for StorageError {
    fn from(value: String) -> Self {
        Self::Message(value)
    }
}
impl From<std::io::Error> for StorageError {
    fn from(value: std::io::Error) -> Self {
        Self::Message(value.to_string())
    }
}
pub trait DocumentStorage: Send {
    /// Explicit legacy acceptance-fixture hooks. Production UI uses the native
    /// project methods and never silently falls back to these JSON operations.
    fn save(&mut self, path: &Path, document: &Document) -> Result<(), String>;
    fn load(&mut self, path: &Path) -> Result<Document, String>;
    fn save_project(
        &mut self,
        _path: &Path,
        _project: &ProjectFile,
        _mode: SaveMode,
    ) -> Result<SavedProject, StorageError> {
        Err(StorageError::Message(
            "Native project saving is unavailable in this storage adapter".into(),
        ))
    }
    fn open_project(&mut self, _path: &Path) -> Result<LoadedProject, StorageError> {
        Err(StorageError::Message(
            "Native project opening is unavailable in this storage adapter".into(),
        ))
    }
    fn include_placement_available(&self, _document: &Document) -> bool {
        false
    }
    fn prepare_include(&mut self, _request: IncludeRequest) -> Result<IncludedFile, String> {
        Err("Including an editable project is unavailable in this storage adapter".into())
    }
    fn prepare_project_reference(
        &mut self,
        _session: &multicad_core::commands::Session,
        _actor: multicad_core::commands::Actor,
        _referencing_file: Option<&Path>,
        _source_file: &Path,
    ) -> Result<multicad_core::symbols::SymbolPrepared, String> {
        Err("Native project placement is unavailable in this storage adapter".into())
    }
    fn import_source(&mut self, path: &Path) -> Result<LoadedProject, StorageError> {
        let document = self.load(path).map_err(StorageError::Message)?;
        Ok(LoadedProject {
            file: ProjectFile::new(document).map_err(StorageError::Message)?,
            stamp: None,
            diagnostics: vec![
                "Imported source snapshot. Save as a native project to preserve project resources."
                    .into(),
            ],
        })
    }
    fn write_recovery(
        &mut self,
        _project: &ProjectFile,
        _revision: u64,
        _original: Option<&Path>,
    ) -> Result<RecoveryEntry, StorageError> {
        Err(StorageError::Message(
            "Recovery snapshots are unavailable in this storage adapter".into(),
        ))
    }
    /// Update only the caller's random session/tab slot; manual checkpoints use
    /// write_recovery and retain their separate immutable identities.
    fn write_recovery_slot(
        &mut self,
        _project: &ProjectFile,
        _revision: u64,
        _original: Option<&Path>,
        _slot: EntityId,
    ) -> Result<RecoveryEntry, StorageError> {
        Err(StorageError::Message(
            "Automatic recovery slots are unavailable in this storage adapter".into(),
        ))
    }
    fn recoveries(&mut self) -> Result<RecoveryListing, StorageError> {
        Ok(RecoveryListing::default())
    }
    fn restore_recovery(&mut self, _id: EntityId) -> Result<LoadedProject, StorageError> {
        Err(StorageError::Message(
            "Recovery restoration is unavailable in this storage adapter".into(),
        ))
    }
}
pub struct IncludeRequest {
    pub session: multicad_core::commands::PreparationSnapshot,
    pub actor: multicad_core::commands::Actor,
    pub resources: multicad_core::project_file::ProjectResources,
    pub source: ProjectFile,
    pub name: String,
    pub placement: multicad_core::document::Placement,
}
pub struct IncludedFile {
    pub prepared: multicad_core::commands::Prepared,
    pub resources: multicad_core::project_file::ProjectResources,
    pub group: EntityId,
}
pub enum FileRequest {
    InspectInclude(PathBuf),
    Include(Box<IncludeRequest>),
    ImportPreferences(PathBuf),
    ExportPreferences(PathBuf, crate::preferences::Preferences),
    PlaceProject {
        source: PathBuf,
        destination: Option<PathBuf>,
        session: multicad_core::commands::PreparationSnapshot,
        actor: multicad_core::commands::Actor,
    },
    Save {
        path: PathBuf,
        project: ProjectFile,
        mode: SaveMode,
    },
    Open(PathBuf),
    OpenModel(
        PathBuf,
        multicad_core::project_path::ModelFile,
        Option<crate::mechanical_import::MechanicalImportBackendRef>,
    ),
    Import(PathBuf),
    ReadHeightMap(PathBuf),
    ReadImage(PathBuf),
    ReadMesh(PathBuf),
    WriteSheetDxf {
        path: PathBuf,
        bytes: std::sync::Arc<[u8]>,
    },
    WriteViewportPng {
        path: PathBuf,
        image: eframe::egui::ColorImage,
    },
    Snapshot {
        project: ProjectFile,
        revision: u64,
        original: Option<PathBuf>,
        slot: Option<EntityId>,
    },
    Discover,
    Restore(EntityId),
}
pub enum FileResult {
    IncludeSource(Result<(Box<ProjectFile>, bool), String>),
    Included(Result<Box<IncludedFile>, String>),
    ImportedPreferences(Result<crate::preferences::Preferences, String>),
    ExportedPreferences(Result<(), String>),
    SheetDxf(Result<(), String>),
    ViewportPng(Result<(), String>),
    ProjectReference(Result<Box<multicad_core::symbols::SymbolPrepared>, String>),
    HeightMap(Result<multicad_core::model::SurfaceStructurePattern, String>),
    Image(Result<multicad_core::model::imports::raster::Image, String>),
    Mesh(Result<multicad_core::model::imports::MeshReference, String>),
    Model(Result<(Document, Vec<String>), String>),
    Saved(Result<SavedProject, StorageError>),
    Loaded(Result<Box<LoadedProject>, StorageError>),
    Snapshot(Result<RecoveryEntry, StorageError>),
    Discover(Result<RecoveryListing, StorageError>),
}
pub struct FileReply {
    pub id: u64,
    pub result: FileResult,
}
pub struct FileWorker {
    sender: Option<SyncSender<(u64, FileRequest)>>,
    receiver: Receiver<FileReply>,
    next: u64,
}
fn write_sheet_dxf(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}
fn read_mesh(path: &Path) -> Result<multicad_core::model::imports::MeshReference, String> {
    use multicad_core::model::imports::{MeshReference, mesh_file::read_mesh_file};
    let name = path
        .file_name()
        .ok_or("The mesh needs a file name")?
        .to_string_lossy()
        .into_owned();
    MeshReference::from_import(name, &read_mesh_file(path)?).map_err(|error| error.to_string())
}

/// Prepare a standalone model on the file worker, without involving the active
/// project's history, placement tool or save destination.
fn open_model(
    path: &Path,
    format: multicad_core::project_path::ModelFile,
    backend: Option<&dyn crate::mechanical_import::MechanicalImportBackend>,
) -> Result<(Document, Vec<String>), String> {
    use multicad_core::{
        commands::{Actor, Channel, Session},
        model::imports,
        project_path::ModelFile,
    };
    let stem = path
        .file_stem()
        .ok_or("Choose a model file")?
        .to_string_lossy();
    let name = stem.trim();
    let session =
        Session::new(Document::new(name).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let actor = Actor::local(Channel::Ui);
    let mut notes = Vec::new();
    let model = match format {
        ModelFile::Step => {
            let file = backend
                .ok_or("STEP import is unavailable in this host")?
                .read_step(path)?;
            imports::prepare_step_import(&session, 0, actor, &file).map(|p| p.model)
        }
        ModelFile::Kicad => {
            let file = backend.ok_or("KiCad import is unavailable in this host")?.read_kicad(path, 0.)?;
            imports::prepare_kicad_import(&session, 0, actor, &file).map(|p| {
                let approximate = p.components.iter().filter(|(_,_,m)|m.is_none()).count();
                if approximate > 0 {
                    notes.push(crate::localization::localized_format!(
                        "{approximate} approximate component envelopes. Check heights before using clearances.",
                        "{approximate} angenäherte Bauteilhüllen. Vor der Abstandsprüfung Höhen kontrollieren."
                    ));
                }
                notes.extend(p.unsupported.into_iter().take(3));
                p.model
            })
        }
        ModelFile::ThreeMf | ModelFile::Obj => imports::prepare_mesh_reference(
            &session,
            0,
            actor,
            EntityId::new(),
            name.to_owned(),
            &read_mesh(path)?,
        ),
    }
    .map_err(|e| e.to_string())?;
    Ok((model.prepared.document().clone(), notes))
}

impl FileWorker {
    pub fn new(mut storage: Box<dyn DocumentStorage>) -> Result<Self, String> {
        let (send, receive) = mpsc::sync_channel::<(u64, FileRequest)>(4);
        let (reply, replies) = mpsc::sync_channel(4);
        std::thread::Builder::new()
            .name("toskcad-files".into())
            .spawn(move || {
                while let Ok((id, request)) = receive.recv() {
                    let result = match request {
                        FileRequest::InspectInclude(path) => FileResult::IncludeSource(
                            storage
                                .open_project(&path)
                                .map(|loaded| {
                                    let movable =
                                        storage.include_placement_available(&loaded.file.document);
                                    (Box::new(loaded.file), movable)
                                })
                                .map_err(|error| error.to_string()),
                        ),
                        FileRequest::Include(request) => {
                            FileResult::Included(storage.prepare_include(*request).map(Box::new))
                        }
                        FileRequest::PlaceProject {
                            source,
                            destination,
                            session,
                            actor,
                        } => FileResult::ProjectReference(
                            storage
                                .prepare_project_reference(
                                    session.session(),
                                    actor,
                                    destination.as_deref(),
                                    &source,
                                )
                                .map(Box::new),
                        ),
                        FileRequest::Save {
                            path,
                            project,
                            mode,
                        } => FileResult::Saved(storage.save_project(&path, &project, mode)),
                        FileRequest::ImportPreferences(path) => FileResult::ImportedPreferences(
                            crate::preferences::portable::read_preferences(&path),
                        ),
                        FileRequest::ExportPreferences(path, prefs) => {
                            FileResult::ExportedPreferences(
                                crate::preferences::portable::export_preferences(&path, &prefs),
                            )
                        }
                        FileRequest::Open(path) => {
                            FileResult::Loaded(storage.open_project(&path).map(Box::new))
                        }
                        FileRequest::ReadHeightMap(path) => {
                            FileResult::HeightMap(crate::surface_height_map::read(&path))
                        }
                        FileRequest::WriteSheetDxf { path, bytes } => FileResult::SheetDxf(
                            write_sheet_dxf(&path, &bytes).map_err(|e| e.to_string()),
                        ),
                        FileRequest::WriteViewportPng { path, image } => FileResult::ViewportPng(
                            crate::preview_capture::write_png(&path, &image),
                        ),
                        FileRequest::ReadImage(path) => FileResult::Image(
                            std::fs::File::open(path)
                                .map_err(|e| e.to_string())
                                .and_then(|file| {
                                    multicad_core::model::imports::raster::Image::import(file)
                                        .map_err(|e| e.to_string())
                                }),
                        ),
                        FileRequest::ReadMesh(path) => FileResult::Mesh(read_mesh(&path)),
                        FileRequest::OpenModel(path, format, backend) => {
                            FileResult::Model(open_model(&path, format, backend.as_deref()))
                        }
                        FileRequest::Import(path) => {
                            FileResult::Loaded(storage.import_source(&path).map(Box::new))
                        }
                        FileRequest::Snapshot {
                            project,
                            revision,
                            original,
                            slot,
                        } => FileResult::Snapshot(match slot {
                            Some(slot) => storage.write_recovery_slot(
                                &project,
                                revision,
                                original.as_deref(),
                                slot,
                            ),
                            None => storage.write_recovery(&project, revision, original.as_deref()),
                        }),
                        FileRequest::Discover => FileResult::Discover(storage.recoveries()),
                        FileRequest::Restore(id) => {
                            FileResult::Loaded(storage.restore_recovery(id).map(Box::new))
                        }
                    };
                    if reply.send(FileReply { id, result }).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            sender: Some(send),
            receiver: replies,
            next: 0,
        })
    }
    pub fn submit(&mut self, request: FileRequest) -> Result<u64, String> {
        let id = self
            .next
            .checked_add(1)
            .ok_or("File request generation limit reached")?;
        self.sender
            .as_ref()
            .ok_or("File worker is closed")?
            .try_send((id, request))
            .map_err(|e| e.to_string())?;
        self.next = id;
        Ok(id)
    }
    pub fn poll(&self) -> Result<Option<FileReply>, String> {
        match self.receiver.try_recv() {
            Ok(reply) => Ok(Some(reply)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err("File worker stopped".into()),
        }
    }
}
impl Drop for FileWorker {
    fn drop(&mut self) {
        self.sender.take();
    }
}

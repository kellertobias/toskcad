//! The boundary between MCP tools and the owner of a canonical Session. The
//! headless host owns its Session; the desktop host runs the same jobs on the
//! UI thread against the open project, so both produce identical documents.
use crate::error::ToolError;
use multicad_model::GeometryBackend;
use serde::Serialize;
use std::path::PathBuf;

pub use multicad_core::control::{ControlJob as Job, SessionOwner as Target};

/// What a connected client may touch. Shown by `document_info`; tools cannot
/// widen it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Scope {
    /// `headless` owns a private Session; `application` controls one project
    /// open in the desktop window.
    pub mode: &'static str,
    /// `stdio` for a launched server; `local-socket` for the desktop window,
    /// which accepts only same-user local connections. Never a network port.
    pub transport: &'static str,
    /// The only project file `save_project` may write.
    pub project: Option<PathBuf>,
    /// Headless file exchange folder. Window hosts keep this disabled.
    pub export_directory: Option<PathBuf>,
    /// Inspection only: every mutating tool is refused.
    pub read_only: bool,
}

/// The application supplies the same renderer for desktop and stdio hosts.
/// Keep the protocol crate independent of the window and GPU stack.
pub type PngRenderer = fn(
    &multicad_core::document::Document,
    &multicad_model::ModelSnapshot,
    multicad_core::document::EntityId,
    u32,
    u32,
) -> Result<Vec<u8>, String>;

pub trait Host: Send + Sync + 'static {
    fn png_renderer(&self) -> Option<PngRenderer> {
        None
    }
    /// A window can offer a dedicated write-only destination without granting
    /// access to the headless file exchange directory (also used for imports).
    fn drawing_render_directory(&self) -> Option<PathBuf> {
        self.scope().export_directory
    }
    /// User-staged PCB and STEP files only. This never grants native project
    /// access or enables exports to the inbox.
    fn model_import_directory(&self) -> Option<PathBuf> {
        self.scope().export_directory
    }
    /// Use the same solid backend for the document owner and its tool workers.
    fn geometry_backend(&self) -> GeometryBackend {
        GeometryBackend::default()
    }
    /// Detached evidence owned by this application or headless host.
    fn pair_cycle_proofs(&self) -> Option<multicad_model::PairCycleProofStore> {
        None
    }
    fn scope(&self) -> Scope;
    /// Run `job` exactly once on the owner, or return an error without
    /// running it. Jobs are short; native evaluation happens outside them.
    fn submit(&self, job: Job) -> Result<(), String>;
}

/// Run a closure on the host's target and wait for its result.
pub fn with<R: Send + 'static>(
    host: &dyn Host,
    f: impl FnOnce(&mut dyn Target) -> R + Send + 'static,
) -> Result<R, ToolError> {
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    host.submit(Box::new(move |target| {
        let _ = send.send(target.map(f));
    }))
    .map_err(|e| ToolError::new("unavailable", e))?;
    receive
        .recv()
        .map_err(|_| ToolError::new("unavailable", "The document owner closed before replying"))?
        .map_err(|e| ToolError::new("unavailable", e))
}

//! Compiled native file dialogs, parented to the application window. The UI
//! receives only a chosen path or cancellation, never platform window handles.
use multicad_ui::{
    CreationContext,
    file_picker::{FilePicker, Kind, Reply, Request},
    localization::text,
};
use std::sync::mpsc::{self, Receiver, TryRecvError};
pub struct NativePicker {
    parent: rfd::AsyncFileDialog,
    pending: Option<(u64, Receiver<Reply>)>,
}
impl NativePicker {
    pub fn new(context: &CreationContext<'_>) -> Self {
        Self {
            parent: rfd::AsyncFileDialog::new().set_parent(context),
            pending: None,
        }
    }
}
impl FilePicker for NativePicker {
    fn start(&mut self, request: Request) -> Result<(), String> {
        if self.pending.is_some() {
            return Err(text("A native file dialog is already open").into());
        }
        let mut dialog = self.parent.clone().set_title(text(match request.kind {
            Kind::ImportPreferences => "Import settings",
            Kind::ExportPreferences => "Export settings",
            Kind::OpenDocument => "Open project, drawing or model",
            Kind::OpenProject => "Open ToskCAD project",
            Kind::ScriptEditor => "Choose editor",
            Kind::SaveProject => "Save ToskCAD project",
            Kind::ImportSource => "Import source snapshot",
            Kind::ImportArtwork => "Import DXF or SVG artwork",
            Kind::ReferenceImage => "Reference image",
            Kind::PlaceMesh => "Place from file",
            Kind::ImportStep => "Import or update a STEP file",
            Kind::ImportKicad => "Import or update a KiCad board",
            Kind::PreviewImage => "Choose a PNG preview image",
            Kind::ImportHeightMap => "Choose an 8-bit grayscale PNG height map",
            Kind::SavePrintPackage => "Save 3MF print package",
            Kind::SaveCsv => "Export schedule CSV",
            Kind::SaveSheetDxf => "Export sheet DXF",
            Kind::SaveViewportPng => "Export viewport PNG",
            Kind::SaveExportArchive => "Save export ZIP",
            Kind::ChooseFolder => "Choose export output folder",
        }));
        dialog = match request.kind {
            Kind::OpenDocument => {
                let mut extensions = multicad_core::project_path::OPEN_EXTENSIONS.to_vec();
                extensions.extend([
                    "dxf",
                    "DXF",
                    "step",
                    "STEP",
                    "stp",
                    "STP",
                    "3mf",
                    "3MF",
                    "obj",
                    "OBJ",
                    "kicad_pcb",
                    "KICAD_PCB",
                ]);
                dialog.add_filter(
                    text("ToskCAD, DXF, STEP, 3MF, OBJ and KiCad PCB"),
                    &extensions,
                )
            }
            Kind::ImportPreferences | Kind::ExportPreferences => {
                dialog.add_filter(text("ToskCAD settings"), &["json"])
            }
            Kind::ImportSource => dialog.add_filter(text("Source snapshot"), &["json"]),
            Kind::ImportArtwork => dialog.add_filter(text("DXF or SVG artwork"), &["dxf", "svg"]),
            Kind::ReferenceImage => dialog.add_filter(
                text("PNG or JPEG image"),
                &["png", "jpg", "jpeg", "PNG", "JPG", "JPEG"],
            ),
            Kind::PlaceMesh => dialog.add_filter(
                text("STL, OBJ or 3MF mesh"),
                &["stl", "3mf", "obj", "STL", "3MF", "OBJ"],
            ),
            Kind::ImportStep => {
                dialog.add_filter(text("STEP file"), &["step", "stp", "STEP", "STP"])
            }
            Kind::ImportKicad => dialog.add_filter(text("KiCad board"), &["kicad_pcb"]),
            Kind::PreviewImage => dialog.add_filter(text("PNG image"), &["png"]),
            Kind::ImportHeightMap => dialog.add_filter(text("Grayscale PNG"), &["png"]),
            Kind::SavePrintPackage => dialog.add_filter(text("3MF print package"), &["3mf"]),
            Kind::SaveCsv => dialog.add_filter(text("CSV schedule"), &["csv"]),
            Kind::SaveSheetDxf => dialog.add_filter("DXF", &["dxf"]),
            Kind::SaveViewportPng => dialog.add_filter(text("PNG image"), &["png"]),
            Kind::SaveExportArchive => dialog.add_filter(text("ZIP archive"), &["zip"]),
            Kind::ChooseFolder | Kind::ScriptEditor => dialog,
            _ => dialog.add_filter(
                text("ToskCAD project"),
                &multicad_core::project_path::OPEN_EXTENSIONS,
            ),
        };
        if let Some(path) = &request.directory {
            dialog = dialog.set_directory(path);
        }
        if let Some(name) = &request.suggested_name {
            dialog = dialog.set_file_name(name);
        }
        // Start on the window thread: macOS creates an attached native sheet.
        // Poll its future on a bounded worker; AppKit dispatch stays in rfd.
        let future: std::pin::Pin<
            Box<dyn std::future::Future<Output = Option<rfd::FileHandle>> + Send>,
        > = if matches!(
            request.kind,
            Kind::SaveProject
                | Kind::SavePrintPackage
                | Kind::ExportPreferences
                | Kind::SaveCsv
                | Kind::SaveSheetDxf
                | Kind::SaveViewportPng
                | Kind::SaveExportArchive
        ) {
            Box::pin(dialog.save_file())
        } else if request.kind == Kind::ChooseFolder {
            Box::pin(dialog.pick_folder())
        } else {
            Box::pin(dialog.pick_file())
        };
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("toskcad-file-picker".into())
            .spawn(move || {
                let picked = pollster::block_on(future).map(|file| {
                    let mut path = file.path().to_path_buf();
                    if request.kind == Kind::SaveProject {
                        path = multicad_core::project_path::complete_save_path(path);
                    }
                    if request.kind == Kind::SavePrintPackage && path.extension().is_none() {
                        path.set_extension("3mf");
                    }
                    if request.kind == Kind::ExportPreferences && path.extension().is_none() {
                        path.set_extension("json");
                    }
                    if request.kind == Kind::SaveCsv && path.extension().is_none() {
                        path.set_extension("csv");
                    }
                    if request.kind == Kind::SaveExportArchive && path.extension().is_none() {
                        path.set_extension("zip");
                    }
                    path
                });
                let _ = tx.send(Reply {
                    id: request.id,
                    result: Ok(picked),
                });
            })
            .map_err(|e| e.to_string())?;
        self.pending = Some((request.id, rx));
        Ok(())
    }
    fn poll(&mut self) -> Option<Reply> {
        let (id, rx) = self.pending.as_ref()?;
        let reply = match rx.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Reply {
                id: *id,
                result: Err(text("The native file dialog closed without a result").into()),
            },
        };
        self.pending = None;
        Some(reply)
    }
}

use super::*;
use crate::{
    application::ui_harness::{Harness, Storage},
    file_picker::{FilePicker, Kind, Reply, Request},
    registry::Command,
};
use multicad_core::{commands::Channel, document::Document};
use std::sync::Arc;

const PLATE: &[u8] =
    include_bytes!("../../../../multicad-core/tests/fixtures/sketch_import/plate.dxf");

fn harness() -> Harness {
    Harness::new(Document::new("Keep my work").unwrap())
}

fn wait(h: &mut Harness) {
    h.until("DXF preview", |app| {
        app.dxf_preview
            .as_ref()
            .is_some_and(|v| !matches!(v.state, State::Reading(_)))
    });
    h.frame(vec![]);
}

struct Picker(PathBuf, Option<u64>);
impl FilePicker for Picker {
    fn start(&mut self, request: Request) -> Result<(), String> {
        assert_eq!(request.kind, Kind::OpenDocument);
        self.1 = Some(request.id);
        Ok(())
    }
    fn poll(&mut self) -> Option<Reply> {
        self.1.take().map(|id| Reply {
            id,
            result: Ok(Some(self.0.clone())),
        })
    }
}

#[test]
fn open_dialog_previews_real_dxf_with_zoom_layers_and_no_project_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Bolt plate.DXF");
    std::fs::write(&path, PLATE).unwrap();
    let mut h = harness();
    h.app
        .invoke(
            Command::Parameter,
            &["plate_width", "mm", "125"],
            Channel::CommandLine,
        )
        .unwrap();
    assert!(h.app.current().session.dirty());
    let before = h.app.current().session.document().clone();
    let revision = h.revision();
    h.app.set_file_picker(Box::new(Picker(path.clone(), None)));
    h.app.invoke(Command::Open, &[], Channel::Ui).unwrap();
    wait(&mut h);
    let labels = h.texts();
    for label in [
        "DXF preview",
        "Read-only",
        "Partial preview",
        "Bolt plate.DXF",
        "PLATE",
    ] {
        assert!(
            labels.iter().any(|t| t == label),
            "Missing {label} in {labels:?}"
        );
    }
    assert!(h.app.file_action.is_none());
    h.click_label("NOTES");
    assert!(!h.texts().iter().any(|t| t == "PLATE"));
    h.click_label("Show all");
    assert!(h.texts().iter().any(|t| t == "PLATE"));
    h.click_label("+");
    assert!(h.texts().iter().any(|t| t == "125%"));
    h.click_label("Fit drawing");
    assert!(h.texts().iter().any(|t| t == "100%"));
    h.key(egui::Key::Escape);
    assert!(h.app.dxf_preview.is_none());
    assert_eq!(h.app.current().session.document(), &before);
    assert_eq!(h.revision(), revision);
    assert!(h.app.current().session.dirty());
    assert_eq!(h.app.projects.len(), 1);
    assert!(h.app.recents.is_empty());
    assert_eq!(std::fs::read(path).unwrap(), PLATE);
}

#[test]
fn command_line_open_handles_point_only_drawings_without_creating_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mark.dxf");
    std::fs::write(
        &path,
        "0\nSECTION\n2\nENTITIES\n0\nPOINT\n10\n2\n20\n3\n0\nENDSEC\n0\nEOF\n",
    )
    .unwrap();
    let mut h = harness();
    h.app
        .invoke(
            Command::Open,
            &[path.to_str().unwrap()],
            Channel::CommandLine,
        )
        .unwrap();
    wait(&mut h);
    assert!(h.texts().iter().any(|t| t == "0.00 × 0.00 drawing units"));
    let key = egui::Event::Key {
        key: egui::Key::W,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    };
    h.frame(vec![key]);
    assert!(h.app.dxf_preview.is_none());
    assert_eq!(h.app.current().session.document().name(), "Keep my work");
}

#[derive(Debug)]
struct Dropped(PathBuf);
impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        panic!("Only the bounded worker reads a local file")
    }
}

#[test]
fn drop_in_welcome_uses_raw_units_and_returns_to_welcome() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.dxf");
    std::fs::write(
        &path,
        "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n12\n21\n9\n0\nENDSEC\n0\nEOF\n",
    )
    .unwrap();
    let mut h = harness();
    h.app = Application::welcome(Box::new(Storage)).unwrap();
    h.ctx
        .run_ui(
            egui::RawInput {
                dropped_files: vec![Arc::new(Dropped(path))],
                ..Default::default()
            },
            |ui| h.app.show(ui),
        )
        .drop_without_applying_deltas();
    wait(&mut h);
    assert!(h.texts().iter().any(|t| t == "12.00 × 9.00 drawing units"));
    h.click_label("Close preview");
    assert!(h.app.dxf_preview.is_none());
    assert!(h.texts().iter().any(|t| t == "Welcome to ToskCAD"));
    assert!(!h.app.should_defer_close());
}

#[test]
fn bad_file_does_not_consume_the_next_queued_open_or_modify_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("binary.dxf");
    let good = dir.path().join("plate.dxf");
    std::fs::write(&bad, b"AutoCAD Binary DXF").unwrap();
    std::fs::write(&good, PLATE).unwrap();
    let mut h = harness();
    h.app.request_open_documents([bad, good.clone(), good]);
    wait(&mut h);
    assert!(h.texts().iter().any(|t| t.contains("ASCII DXF")));
    assert_eq!(h.app.document_opens.len(), 1);
    h.key(egui::Key::Escape);
    wait(&mut h);
    assert!(h.texts().iter().any(|t| t == "PLATE"));
    assert!(h.app.document_opens.is_empty());
    assert_eq!(h.revision(), 0);
}

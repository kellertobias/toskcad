use super::{
    super::ui_harness::{Harness, Storage},
    *,
};
use crate::storage::{LoadedProject, SaveMode, SavedProject, StorageError};
use multicad_core::project_file::ContentHash;
use std::{path::Path, sync::mpsc};

const VERSION: &str = "99.4.2";

struct Host {
    events: mpsc::Receiver<StartupUpdateEvent>,
    decisions: mpsc::Sender<StartupUpdateDecision>,
}

impl StartupUpdate for Host {
    fn poll(&mut self) -> Option<StartupUpdateEvent> {
        self.events.try_recv().ok()
    }

    fn respond(&mut self, decision: StartupUpdateDecision) {
        self.decisions.send(decision).unwrap();
    }
}

fn startup(
    app: &mut Application,
) -> (
    mpsc::Sender<StartupUpdateEvent>,
    mpsc::Receiver<StartupUpdateDecision>,
) {
    let (events, inbox) = mpsc::channel();
    let (outbox, decisions) = mpsc::channel();
    app.set_startup_update(Box::new(Host {
        events: inbox,
        decisions: outbox,
    }));
    (events, decisions)
}

fn harness() -> Harness {
    Harness::new(Document::new("Project while updating").unwrap())
}

fn welcome() -> Harness {
    let mut h = harness();
    h.app = Application::welcome(Box::new(Storage)).unwrap();
    h.app.pending_files.clear();
    h
}

fn offer(events: &mpsc::Sender<StartupUpdateEvent>) {
    events
        .send(StartupUpdateEvent::Offer {
            version: VERSION.into(),
        })
        .unwrap();
}

fn painted(h: &mut Harness, phrase: &str) -> bool {
    h.frame(vec![]);
    h.texts().iter().any(|text| text.contains(phrase))
}

fn begin_download(h: &mut Harness, decisions: &mpsc::Receiver<StartupUpdateDecision>) {
    assert!(painted(h, "ToskCAD update available"));
    h.click_label("Yes");
    assert_eq!(decisions.try_recv(), Ok(StartupUpdateDecision::Download));
}

fn expect_unsaved_prompt(h: &mut Harness) {
    h.frame(vec![]);
    assert!(h.app.close_confirm && !h.app.close_allowed);
    h.frame(vec![]);
    h.frame(vec![h.app.close_backdrop.testing_screenshot()]);
    assert!(painted(h, "Save your work before restarting ToskCAD?"));
}

#[test]
fn welcome_offers_the_version_and_distinguishes_defer_and_skip() {
    let mut h = welcome();
    let (events, decisions) = startup(&mut h.app);
    assert!(painted(&mut h, "Welcome to ToskCAD"));
    assert!(!painted(&mut h, "ToskCAD update available"));
    offer(&events);
    assert!(painted(&mut h, VERSION));
    assert!(painted(&mut h, "ToskCAD update available"));
    h.key(egui::Key::Escape);
    assert_eq!(decisions.try_recv(), Ok(StartupUpdateDecision::Later));
    assert!(!painted(&mut h, "ToskCAD update available"));

    h.app
        .set_system_language(crate::localization::Language::German);
    let (events, decisions) = startup(&mut h.app);
    offer(&events);
    assert!(painted(&mut h, "Update für ToskCAD verfügbar"));
    h.click_label("Nicht noch einmal fragen");
    assert_eq!(decisions.try_recv(), Ok(StartupUpdateDecision::SkipVersion));
    assert!(painted(&mut h, "Update-Einstellung wird gespeichert"));
    events.send(StartupUpdateEvent::PreferenceSaved).unwrap();
    assert!(!painted(&mut h, "Update-Einstellung wird gespeichert"));
    assert!(decisions.try_recv().is_err());
}

#[test]
fn failure_to_remember_a_version_is_visible_and_can_be_dismissed() {
    let mut h = welcome();
    let (events, decisions) = startup(&mut h.app);
    offer(&events);
    assert!(painted(&mut h, "ToskCAD update available"));
    h.click_label("Don’t ask again");
    assert_eq!(decisions.try_recv(), Ok(StartupUpdateDecision::SkipVersion));
    events
        .send(StartupUpdateEvent::Failed {
            message: "Preference folder is read-only".into(),
        })
        .unwrap();
    assert!(painted(
        &mut h,
        "ToskCAD could not save your update preference"
    ));
    assert!(painted(&mut h, "Preference folder is read-only"));
    h.key(egui::Key::Escape);
    assert_eq!(decisions.try_recv(), Ok(StartupUpdateDecision::Later));
    assert!(!h.app.close_allowed);
}

#[test]
fn startup_waits_for_an_existing_modal_and_download_does_not_block_the_project() {
    let mut h = harness();
    h.app.settings_open = true;
    let (events, decisions) = startup(&mut h.app);
    offer(&events);
    assert!(!painted(&mut h, "ToskCAD update available"));
    h.key(egui::Key::Escape);
    assert!(decisions.try_recv().is_err());
    begin_download(&mut h, &decisions);
    events
        .send(StartupUpdateEvent::DownloadProgress {
            downloaded: 3,
            total: Some(4),
        })
        .unwrap();
    assert!(painted(&mut h, "Downloading update"));
    assert!(painted(&mut h, "75%"));
    h.click_label("Project");
    assert_eq!(h.app.mode(), Mode::Parameters);
    events
        .send(StartupUpdateEvent::Failed {
            message: "Published checksum mismatch".into(),
        })
        .unwrap();
    assert!(painted(&mut h, "Published checksum mismatch"));
    assert!(!h.app.close_allowed);
    h.click_label("Close");
    assert_eq!(decisions.try_recv(), Ok(StartupUpdateDecision::Later));
    assert!(decisions.try_recv().is_err());
}

#[test]
fn a_verified_update_restarts_the_clean_welcome_once() {
    let mut h = welcome();
    let (events, decisions) = startup(&mut h.app);
    offer(&events);
    begin_download(&mut h, &decisions);
    events.send(StartupUpdateEvent::Ready).unwrap();
    let out = h.render(vec![]);
    assert!(
        out.viewport_output
            .values()
            .any(|viewport| { viewport.commands.contains(&egui::ViewportCommand::Close) })
    );
    out.drop_without_applying_deltas();
    assert_eq!(decisions.try_recv(), Ok(StartupUpdateDecision::Restart));
    assert!(h.app.close_allowed);
    h.frame(vec![]);
    assert!(decisions.try_recv().is_err());
}

#[test]
fn cancel_unsaved_close_preserves_the_document_and_staged_restart() {
    let mut h = harness();
    h.app
        .current_mut()
        .session
        .apply(Request {
            expected_revision: 0,
            actor: Actor::local(Channel::Ui),
            label: "Update fixture edit".into(),
            edits: vec![Mutation::RenameDocument("Keep this unsaved edit".into())],
        })
        .unwrap();
    let (events, decisions) = startup(&mut h.app);
    offer(&events);
    begin_download(&mut h, &decisions);
    events.send(StartupUpdateEvent::Ready).unwrap();
    expect_unsaved_prompt(&mut h);
    assert!(decisions.try_recv().is_err());

    h.key(egui::Key::Escape);
    assert!(painted(&mut h, "Update ready to install"));
    assert!(!h.app.close_confirm && !h.app.close_allowed);
    assert_eq!(
        h.app.current().session.document().name(),
        "Keep this unsaved edit"
    );
    assert!(h.app.current().dirty());
    assert!(decisions.try_recv().is_err());

    h.click_label("Restart");
    expect_unsaved_prompt(&mut h);
    h.click_label("Restart Without Saving");
    assert_eq!(decisions.try_recv(), Ok(StartupUpdateDecision::Restart));
    assert!(h.app.close_allowed);
    assert!(decisions.try_recv().is_err());
}

struct PendingSave {
    started: mpsc::Sender<String>,
    release: mpsc::Receiver<()>,
}

fn stamp() -> FileStamp {
    FileStamp {
        manifest: ContentHash::of(b"update-restart-save"),
        length: 1,
    }
}

impl DocumentStorage for PendingSave {
    fn save(&mut self, _: &Path, _: &Document) -> Result<(), String> {
        panic!("native save required")
    }

    fn load(&mut self, _: &Path) -> Result<Document, String> {
        Err("unused".into())
    }

    fn save_project(
        &mut self,
        _: &Path,
        project: &ProjectFile,
        _: SaveMode,
    ) -> Result<SavedProject, StorageError> {
        self.started
            .send(project.document.name().to_owned())
            .unwrap();
        self.release.recv().unwrap();
        Ok(SavedProject {
            stamp: stamp(),
            warnings: vec![],
        })
    }
}

#[test]
fn save_and_restart_waits_for_the_document_write() {
    let mut h = harness();
    let (started, saved_name) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    h.app = Application::with_document(
        Box::new(PendingSave {
            started,
            release: wait,
        }),
        Document::new("Save this project before updating").unwrap(),
    )
    .unwrap();
    h.app.pending_files.clear();
    h.app.current_mut().path = Some(std::env::temp_dir().join("update-restart-save-fixture.tcd"));
    h.app.current_mut().file_stamp = Some(stamp());
    let (events, decisions) = startup(&mut h.app);
    offer(&events);
    begin_download(&mut h, &decisions);
    events.send(StartupUpdateEvent::Ready).unwrap();
    expect_unsaved_prompt(&mut h);
    h.click_label("Save and Restart");
    h.until("the queued document save", |app| {
        app.pending_files
            .values()
            .any(|file| matches!(file, PendingFile::Save { .. }))
    });
    assert_eq!(
        saved_name.recv_timeout(Duration::from_secs(2)).unwrap(),
        "Save this project before updating"
    );
    assert!(h.app.current().dirty() && !h.app.close_allowed);
    assert!(decisions.try_recv().is_err());
    release.send(()).unwrap();

    h.until("the completed save and restart", |app| app.close_allowed);
    assert!(!h.app.current().dirty());
    assert_eq!(decisions.try_recv(), Ok(StartupUpdateDecision::Restart));
    assert!(decisions.try_recv().is_err());
}

struct IncomingOpen {
    started: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

impl DocumentStorage for IncomingOpen {
    fn save(&mut self, _: &Path, _: &Document) -> Result<(), String> {
        Err("unused".into())
    }

    fn load(&mut self, _: &Path) -> Result<Document, String> {
        Err("unused".into())
    }

    fn open_project(&mut self, _: &Path) -> Result<LoadedProject, StorageError> {
        self.started.send(()).unwrap();
        self.release.recv().unwrap();
        Err(StorageError::Message(
            "The incoming project could not be opened".into(),
        ))
    }
}

#[test]
fn restart_waits_for_a_welcome_open_received_during_download() {
    let mut h = harness();
    let (started, opened) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    h.app = Application::welcome(Box::new(IncomingOpen {
        started,
        release: wait,
    }))
    .unwrap();
    h.app.pending_files.clear();
    let (events, decisions) = startup(&mut h.app);
    offer(&events);
    begin_download(&mut h, &decisions);
    h.app
        .request_open_documents([std::env::temp_dir().join("update-incoming-open.tcd")]);
    events.send(StartupUpdateEvent::Ready).unwrap();
    h.frame(vec![]);
    opened.recv_timeout(Duration::from_secs(2)).unwrap();
    h.frame(vec![]);
    assert!(h.app.file_busy());
    assert!(h.app.welcome && !h.app.close_confirm && !h.app.close_allowed);
    assert!(decisions.try_recv().is_err());
    release.send(()).unwrap();
    h.until("the file-open result before restart", |app| {
        app.close_allowed
    });
    assert!(
        h.app
            .status()
            .0
            .contains("The incoming project could not be opened")
    );
    assert_eq!(decisions.try_recv(), Ok(StartupUpdateDecision::Restart));
}

#[test]
fn restored_install_failure_is_visible_while_ordinary_check_failure_is_quiet() {
    let mut h = welcome();
    let (events, decisions) = startup(&mut h.app);
    events.send(StartupUpdateEvent::Unavailable).unwrap();
    assert!(!painted(&mut h, "Update failed"));
    assert!(decisions.try_recv().is_err());

    let (events, decisions) = startup(&mut h.app);
    events
        .send(StartupUpdateEvent::InstallFailed {
            message: "Installer could not replace the application".into(),
        })
        .unwrap();
    assert!(painted(&mut h, "Your previous version is running"));
    assert!(painted(
        &mut h,
        "Installer could not replace the application"
    ));
    h.click_label("Close");
    assert_eq!(decisions.try_recv(), Ok(StartupUpdateDecision::Later));
}

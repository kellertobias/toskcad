//! Background startup update orchestration for shipped desktop packages.
mod install;
mod skipped_version;
mod transport;

use multicad_core::BuildInfo;
use multicad_ui::application::{
    StartupUpdate, StartupUpdateDecision as Decision, StartupUpdateEvent as Event,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
enum PackageFormat {
    Archive,
    Standalone,
}

const INSTALL_ERROR: &str = "TOSKCAD_UPDATE_ERROR";

enum WorkerEvent {
    Status(Event),
    Ready(install::PreparedUpdate),
}

enum Choice {
    Download,
    Later,
    SkipVersion(mpsc::Sender<()>),
}

pub(super) struct Controller {
    events: mpsc::Receiver<WorkerEvent>,
    choices: mpsc::Sender<Choice>,
    prepared: Option<install::PreparedUpdate>,
    restart: Restart,
    saving_skip: Option<mpsc::Receiver<()>>,
    downloading: bool,
    disconnected: bool,
}

#[derive(Clone, Default)]
pub(super) struct Restart(Arc<Mutex<Option<install::PreparedUpdate>>>);

impl Restart {
    pub(super) fn handoff(self) -> Result<(), String> {
        let update = self.0.lock().map_err(|error| error.to_string())?.take();
        if let Some(update) = update {
            match update.handoff() {
                Ok(_helper) => {}
                Err(error) => {
                    // Closing succeeded but the helper could not take over.
                    // Open the existing installation and show the failure.
                    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                    std::process::Command::new(executable)
                        .env(INSTALL_ERROR, &error)
                        .spawn()
                        .map_err(|e| format!("{error}\nCould not reopen ToskCAD: {e}"))?;
                }
            }
        }
        Ok(())
    }
}

impl StartupUpdate for Controller {
    fn poll(&mut self) -> Option<Event> {
        match self.events.try_recv() {
            Ok(WorkerEvent::Status(event)) => {
                if matches!(
                    event,
                    Event::Unavailable
                        | Event::Failed { .. }
                        | Event::InstallFailed { .. }
                        | Event::PreferenceSaved
                ) {
                    self.downloading = false;
                    self.disconnected = true;
                }
                Some(event)
            }
            Ok(WorkerEvent::Ready(update)) => {
                self.downloading = false;
                self.disconnected = true;
                self.prepared = Some(update);
                Some(Event::Ready)
            }
            Err(mpsc::TryRecvError::Disconnected) if !self.disconnected => {
                self.disconnected = true;
                if self.downloading {
                    Some(Event::Failed {
                        message: "The update download stopped unexpectedly.".into(),
                    })
                } else if self.saving_skip.is_some() {
                    Some(Event::Failed {
                        message: "The update preference was not saved.".into(),
                    })
                } else {
                    Some(Event::Unavailable)
                }
            }
            Err(_) => None,
        }
    }

    fn respond(&mut self, decision: Decision) {
        match decision {
            Decision::Restart => {
                if let Ok(mut approved) = self.restart.0.lock()
                    && let Some(update) = self.prepared.take()
                {
                    *approved = Some(update);
                }
            }
            Decision::Download => {
                self.downloading = true;
                let _ = self.choices.send(Choice::Download);
            }
            Decision::Later => {
                self.prepared = None;
                let _ = self.choices.send(Choice::Later);
            }
            Decision::SkipVersion => {
                let (saved, finished) = mpsc::channel();
                if self.choices.send(Choice::SkipVersion(saved)).is_ok() {
                    self.saving_skip = Some(finished);
                }
            }
        }
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        // The user may quit immediately after dismissing an offer. Let the
        // short preference write finish without joining a network operation.
        if let Some(saved) = self.saving_skip.take() {
            let _ = saved.recv_timeout(Duration::from_secs(3));
        }
    }
}

pub(super) fn startup(build: BuildInfo) -> Option<(Controller, Restart)> {
    install::clean_previous_helper();
    if let Some(message) = std::env::var(INSTALL_ERROR)
        .or_else(|_| std::env::var("MULTICAD_UPDATE_ERROR"))
        .ok()
        .filter(|message| !message.is_empty() && message.len() <= 4096)
    {
        return start_worker(move |events, _| {
            let _ = events.send(WorkerEvent::Status(Event::InstallFailed { message }));
        });
    }
    if !build
        .commit
        .is_some_and(|sha| sha.len() == 40 && sha.bytes().all(|byte| byte.is_ascii_hexdigit()))
        || semver::Version::parse(build.version).is_err()
    {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let installation = install::Installation::detect(&exe)?;
    let package = match (installation.target(), installation.format()) {
        ("macos-arm64", PackageFormat::Archive) => transport::Package::MacosArm64,
        ("linux-x64", PackageFormat::Archive) => transport::Package::LinuxX64,
        ("linux-arm64", PackageFormat::Archive) => transport::Package::LinuxArm64,
        ("windows-x64", PackageFormat::Archive) => transport::Package::WindowsX64Zip,
        ("windows-x64", PackageFormat::Standalone) => transport::Package::WindowsX64Exe,
        _ => return None,
    };
    let recovery = crate::files::ProjectStore::default().recovery_directory;
    let preference = recovery.parent()?.join("skipped-update-version");
    start_worker(move |events, choices| {
        run_worker(
            build.version,
            installation,
            package,
            preference,
            events,
            choices,
        );
    })
}

fn start_worker(
    run: impl FnOnce(mpsc::Sender<WorkerEvent>, mpsc::Receiver<Choice>) + Send + 'static,
) -> Option<(Controller, Restart)> {
    let (events_tx, events) = mpsc::channel();
    let (choices, choices_rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("toskcad-update".into())
        .spawn(move || run(events_tx, choices_rx))
        .ok()?;
    let restart = Restart::default();
    Some((
        Controller {
            events,
            choices,
            prepared: None,
            restart: restart.clone(),
            saving_skip: None,
            downloading: false,
            disconnected: false,
        },
        restart,
    ))
}

fn run_worker(
    current: &str,
    installation: install::Installation,
    package: transport::Package,
    preference: PathBuf,
    events: mpsc::Sender<WorkerEvent>,
    choices: mpsc::Receiver<Choice>,
) {
    let status = |event| events.send(WorkerEvent::Status(event)).is_ok();
    let offer = transport::check(current, package)
        .ok()
        .flatten()
        .filter(|offer| !skipped_version::matches(&preference, &offer.version));
    let Some(offer) = offer else {
        let _ = status(Event::Unavailable);
        return;
    };
    if !status(Event::Offer {
        version: offer.version.clone(),
    }) {
        return;
    }
    match choices.recv() {
        Ok(Choice::Download) => {
            let _ = status(Event::DownloadProgress {
                downloaded: 0,
                total: Some(offer.size),
            });
            match prepare_update(&installation, &offer, |downloaded, total| {
                let _ = status(Event::DownloadProgress {
                    downloaded,
                    total: Some(total),
                });
            }) {
                Ok(update) => {
                    let _ = events.send(WorkerEvent::Ready(update));
                }
                Err(message) => {
                    let _ = status(Event::Failed { message });
                }
            }
        }
        Ok(Choice::SkipVersion(saved)) => {
            let event = match skipped_version::save(&preference, &offer.version) {
                Ok(()) => Event::PreferenceSaved,
                Err(error) => Event::Failed {
                    message: error.to_string(),
                },
            };
            let _ = status(event);
            let _ = saved.send(());
        }
        _ => {}
    }
}

fn prepare_update(
    installation: &install::Installation,
    offer: &transport::Offer,
    mut progress: impl FnMut(u64, u64),
) -> Result<install::PreparedUpdate, String> {
    installation.check_can_replace()?;
    let download = tempfile::Builder::new()
        .prefix("toskcad-download-")
        .tempdir()
        .map_err(|error| format!("Could not prepare an update download folder: {error}"))?;
    let asset = download.path().join(&offer.filename);
    let mut last_percent = None;
    let sha256 = transport::download(offer, &asset, |downloaded, total| {
        let percent = downloaded.saturating_mul(100).checked_div(total);
        if last_percent != percent {
            last_percent = percent;
            progress(downloaded, total);
        }
    })?;
    install::prepare(installation, &asset, &offer.version, &sha256, None)
}

pub(super) fn finish_update(path: &Path) -> Result<(), String> {
    install::finish_helper(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_immediately_after_skip_waits_for_the_preference_write() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("skipped-update-version");
        let worker_path = path.clone();
        let (mut controller, _) = start_worker(move |_, choices| {
            let Ok(Choice::SkipVersion(saved)) = choices.recv() else {
                panic!("expected a version dismissal");
            };
            skipped_version::save(&worker_path, "0.16.0").unwrap();
            let _ = saved.send(());
        })
        .unwrap();
        controller.respond(Decision::SkipVersion);
        drop(controller);
        assert!(skipped_version::matches(&path, "0.16.0"));
        assert!(!skipped_version::matches(&path, "0.16.1"));
    }
}

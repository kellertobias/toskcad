//! Presentation of the desktop startup check. The native host owns network
//! I/O, version suppression, checksum verification and package installation.
use super::*;
use crate::localization::{feedback, localized_format, text};
use std::time::Duration;
#[cfg(test)]
#[path = "startup_update_tests.rs"]
mod tests;

/// The UI calls these methods on its frame thread. The adapter queues work
/// and returns immediately. The host installs only after the window closes.
pub trait StartupUpdate: 'static {
    fn poll(&mut self) -> Option<StartupUpdateEvent>;
    fn respond(&mut self, decision: StartupUpdateDecision);
}

#[derive(Debug, PartialEq, Eq)]
pub enum StartupUpdateEvent {
    Unavailable,
    Offer { version: String },
    DownloadProgress { downloaded: u64, total: Option<u64> },
    Ready,
    PreferenceSaved,
    Failed { message: String },
    InstallFailed { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupUpdateDecision {
    Download,
    Later,
    SkipVersion,
    /// The user approved installation and passed the normal close guard.
    Restart,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Checking,
    Offered,
    SavingPreference,
    Downloading {
        downloaded: u64,
        total: Option<u64>,
    },
    Ready {
        automatic_restart: bool,
    },
    Restarting,
    Failed {
        reason: Failure,
        message: String,
    },
}

#[derive(Clone, Copy)]
enum Failure {
    Download,
    Installation,
    Preference,
}

#[derive(Default)]
pub(super) struct State {
    host: Option<Box<dyn StartupUpdate>>,
    version: String,
    phase: Phase,
    modal: bool,
}

impl State {
    fn waiting(&self) -> bool {
        matches!(
            self.phase,
            Phase::Checking | Phase::Downloading { .. } | Phase::SavingPreference
        )
    }

    fn poll(&mut self, ctx: &egui::Context) {
        for _ in 0..32 {
            if !self.waiting() {
                break;
            }
            let Some(event) = self.host.as_mut().and_then(|host| host.poll()) else {
                break;
            };
            match (&self.phase, event) {
                (Phase::Checking, StartupUpdateEvent::Offer { version }) => {
                    self.version = version;
                    self.phase = Phase::Offered;
                }
                (
                    Phase::Checking,
                    StartupUpdateEvent::Unavailable | StartupUpdateEvent::Failed { .. },
                ) => {
                    self.phase = Phase::Idle;
                }
                (Phase::Checking, StartupUpdateEvent::InstallFailed { message }) => {
                    self.phase = Phase::Failed {
                        reason: Failure::Installation,
                        message,
                    };
                }
                (Phase::SavingPreference, StartupUpdateEvent::PreferenceSaved) => {
                    self.phase = Phase::Idle;
                }
                (Phase::SavingPreference, StartupUpdateEvent::Failed { message }) => {
                    self.phase = Phase::Failed {
                        reason: Failure::Preference,
                        message,
                    };
                }
                (Phase::SavingPreference, StartupUpdateEvent::Unavailable) => {
                    self.phase = Phase::Failed {
                        reason: Failure::Preference,
                        message: String::new(),
                    };
                }
                (
                    Phase::Downloading { .. },
                    StartupUpdateEvent::DownloadProgress { downloaded, total },
                ) => {
                    self.phase = Phase::Downloading { downloaded, total };
                }
                (Phase::Downloading { .. }, StartupUpdateEvent::Ready) => {
                    self.phase = Phase::Ready {
                        automatic_restart: true,
                    };
                }
                (Phase::Downloading { .. }, StartupUpdateEvent::Failed { message }) => {
                    self.phase = Phase::Failed {
                        reason: Failure::Download,
                        message,
                    };
                }
                _ => {}
            }
        }
        if self.waiting() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn respond(&mut self, decision: StartupUpdateDecision) {
        if let Some(host) = &mut self.host {
            host.respond(decision);
        }
    }

    pub(super) fn modal_visible(&self) -> bool {
        self.modal
    }

    pub(super) fn restarting(&self) -> bool {
        matches!(self.phase, Phase::Restarting)
    }

    pub(super) fn cancel_restart(&mut self) {
        if self.restarting() {
            self.phase = Phase::Ready {
                automatic_restart: false,
            };
        }
    }

    pub(super) fn authorize_restart(&mut self) {
        if self.restarting() {
            self.respond(StartupUpdateDecision::Restart);
            self.phase = Phase::Idle;
        }
    }
}

impl Application {
    pub fn set_startup_update(&mut self, host: Box<dyn StartupUpdate>) {
        self.startup_update = State {
            host: Some(host),
            phase: Phase::Checking,
            ..Default::default()
        };
    }

    pub(super) fn prepare_startup_update_frame(&mut self, ctx: &egui::Context) {
        self.startup_update.poll(ctx);
        self.startup_update.modal = matches!(
            self.startup_update.phase,
            Phase::Offered | Phase::Ready { .. } | Phase::Failed { .. }
        ) && !self.startup_update_obstructed(ctx);
    }

    fn startup_update_obstructed(&self, ctx: &egui::Context) -> bool {
        self.close_allowed
            || self.close_after_recents
            || self.close_confirm
            || self.close_project_confirm.is_some()
            || self.parameter_leave.is_some()
            || self.file_action.is_some()
            || self.file_busy()
            || !self.document_opens.is_empty()
            || self.replacement.is_some()
            || self.recovery_open
            || self.examples.open
            || self.import_open
            || self.history_open
            || self.find_open
            || self.shortcut_help
            || self.render_preview.is_some()
            || self.settings_open
            || self.library_management_open
            || self.current().exchange.drawing_pdf_open()
            || self.current().exchange.panel_cut_list_open()
            || self.current().sketch.symbol_library_active()
            || self.current().sketch.gizmo_custom_orientation_open()
            || self.current().equipment_catalog.is_some()
            || self.current().planting_catalog
            || crate::modeling::exact_gizmo_entry_open(ctx)
            || egui::Popup::is_any_open(ctx)
    }

    pub(super) fn show_startup_update(&mut self, ctx: &egui::Context) {
        let version = &self.startup_update.version;
        if let Phase::Downloading { downloaded, total } = self.startup_update.phase {
            if !self.startup_update_obstructed(ctx) {
                show_progress(ctx, version, downloaded, total);
            }
            return;
        }
        if matches!(self.startup_update.phase, Phase::SavingPreference) {
            if !self.startup_update_obstructed(ctx) {
                update_status_window(ctx, "Saving update preference…", |ui| {
                    ui.spinner();
                });
            }
            return;
        }
        if !self.startup_update.modal_visible() {
            return;
        }
        let choice = match &self.startup_update.phase {
            Phase::Offered => offer_dialog(ctx, version),
            Phase::Ready { automatic_restart } => ready_dialog(ctx, version)
                .or(automatic_restart.then_some(StartupUpdateDecision::Restart)),
            Phase::Failed { reason, message } => failure_dialog(ctx, version, *reason, message),
            _ => None,
        };
        if let Some(decision) = choice {
            if decision == StartupUpdateDecision::Restart {
                self.startup_update.phase = Phase::Restarting;
                self.request_application_close(ctx, true);
            } else {
                self.startup_update.respond(decision);
                self.startup_update.phase = match decision {
                    StartupUpdateDecision::Download => Phase::Downloading {
                        downloaded: 0,
                        total: None,
                    },
                    StartupUpdateDecision::SkipVersion => Phase::SavingPreference,
                    _ => Phase::Idle,
                };
            }
            ctx.request_repaint();
        }
    }
}

fn offer_dialog(ctx: &egui::Context, version: &str) -> Option<StartupUpdateDecision> {
    use StartupUpdateDecision::{Download, Later, SkipVersion};
    let response = controls::modal(
        ctx,
        "startup-update-offer",
        "ToskCAD update available",
        |ui| {
            ui.label(localized_format!(
                "ToskCAD {version} is available. Download and install it now?",
                "ToskCAD {version} ist verfügbar. Jetzt herunterladen und installieren?"
            ));
            ui.add_space(6.);
            ui.weak(text("You can keep working during the download. ToskCAD will ask about unsaved work before restarting."));
            ui.add_space(16.);
            ui.horizontal_wrapped(|ui| {
                let skip =
                    controls::dialog_action(ui, text("Don’t ask again"), "", 155., true, None);
                let later = controls::dialog_action(ui, text("Later"), "", 90., true, None);
                let yes = primary_action(ui, "Yes");
                skip.on_hover_text(text("Skip prompts for this version only."))
                    .clicked()
                    .then_some(SkipVersion)
                    .or_else(|| later.clicked().then_some(Later))
                    .or_else(|| yes.clicked().then_some(Download))
            })
            .inner
        },
    );
    modal_choice(response)
}

fn ready_dialog(ctx: &egui::Context, version: &str) -> Option<StartupUpdateDecision> {
    let response = controls::modal(
        ctx,
        "startup-update-ready",
        "Update ready to install",
        |ui| {
            ui.label(localized_format!(
                "Restart to install ToskCAD {version}.",
                "Starten Sie ToskCAD neu, um Version {version} zu installieren."
            ));
            ui.add_space(16.);
            ui.horizontal(|ui| {
                let later = controls::dialog_action(ui, text("Later"), "", 90., true, None);
                let restart = primary_action(ui, "Restart");
                later
                    .clicked()
                    .then_some(StartupUpdateDecision::Later)
                    .or_else(|| restart.clicked().then_some(StartupUpdateDecision::Restart))
            })
            .inner
        },
    );
    modal_choice(response)
}

fn failure_dialog(
    ctx: &egui::Context,
    version: &str,
    reason: Failure,
    message: &str,
) -> Option<StartupUpdateDecision> {
    let response = controls::modal(ctx, "startup-update-failure", "Update failed", |ui| {
        let detail = match reason {
            Failure::Installation => text("The update could not be installed. Your previous version is running.").into(),
            Failure::Preference => text("ToskCAD could not save your update preference. This version may be offered again the next time you start ToskCAD.").into(),
            Failure::Download => localized_format!(
                "ToskCAD {version} could not be installed. You can try again next time you open ToskCAD.",
                "ToskCAD {version} konnte nicht installiert werden. Beim nächsten Start können Sie es erneut versuchen."
            ),
        };
        ui.label(detail);
        if !message.is_empty() {
            egui::ScrollArea::vertical()
                .max_height(100.)
                .show(ui, |ui| {
                    ui.colored_label(ui.visuals().error_fg_color, feedback(message));
                });
        }
        ui.add_space(12.);
        primary_action(ui, "Close")
            .clicked()
            .then_some(StartupUpdateDecision::Later)
    });
    modal_choice(response)
}

fn modal_choice(
    response: egui::ModalResponse<Option<StartupUpdateDecision>>,
) -> Option<StartupUpdateDecision> {
    if response.should_close() {
        Some(StartupUpdateDecision::Later)
    } else {
        response.inner
    }
}

fn primary_action(ui: &mut egui::Ui, label: &str) -> egui::Response {
    controls::dialog_action(
        ui,
        text(label),
        "",
        120.,
        true,
        Some(ui.visuals().selection.bg_fill),
    )
}

fn show_progress(ctx: &egui::Context, version: &str, downloaded: u64, total: Option<u64>) {
    update_status_window(ctx, "Downloading update", |ui| {
        ui.label(format!("ToskCAD {version}"));
        if let Some(total) = total.filter(|total| *total > 0) {
            let fraction = (downloaded.min(total) as f32) / total as f32;
            ui.add(egui::ProgressBar::new(fraction).show_percentage());
            if downloaded >= total {
                ui.weak(text("Verifying update…"));
            }
        } else {
            ui.horizontal(|ui| {
                ui.spinner();
                if downloaded > 0 {
                    let megabytes = downloaded as f64 / (1024. * 1024.);
                    ui.label(localized_format!(
                        "{megabytes:.1} MiB downloaded",
                        "{megabytes:.1} MiB heruntergeladen"
                    ));
                } else {
                    ui.label(text("Starting download…"));
                }
            });
        }
    });
}

fn update_status_window(ctx: &egui::Context, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    egui::Window::new(text(title))
        .id(egui::Id::new("startup-update-progress"))
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16., -84.))
        .collapsible(false)
        .fade_in(false)
        .movable(false)
        .resizable(false)
        .default_width(224.)
        .show(ctx, content);
}

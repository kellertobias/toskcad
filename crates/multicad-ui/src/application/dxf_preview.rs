//! A read-only view over the source file. Files opened here never become
//! projects, so Save, Undo and recent-project history cannot target the DXF.
mod canvas;
#[cfg(test)]
mod tests;

use super::Application;
use crate::{
    controls, egui,
    icons::{self, Icon},
    localization::text,
};
use canvas::Canvas;
use multicad_core::sketch_import::dxf::{self, Preview};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

pub(super) struct Viewer {
    pub(super) path: PathBuf,
    state: State,
    dismissed: bool,
}

enum State {
    Reading(Receiver<Result<Drawing, String>>),
    Ready(Box<Drawing>),
    Failed(String),
}

struct Drawing {
    preview: Preview,
    canvas: Canvas,
    hidden: BTreeSet<String>,
    layers_open: bool,
}

impl Application {
    pub(super) fn show_dxf_preview(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(viewer) = &mut self.dxf_preview else {
            return false;
        };
        let ctx = ui.ctx();
        viewer.poll(ctx);
        // Yield to the existing save-and-quit flow, including its capture of
        // the actual underlying project, when a window close is requested.
        if self.close_confirm {
            viewer.dismissed = true;
        }
        let visible = !viewer.dismissed;
        if visible && viewer.show(ui) {
            viewer.dismissed = true;
            ui.ctx().request_repaint();
        }
        // Keep a single slot occupied until a dismissed reader finishes.
        if viewer.dismissed && !matches!(viewer.state, State::Reading(_)) {
            self.dxf_preview = None;
            ui.ctx().request_repaint();
        }
        visible
    }
}

impl Viewer {
    pub(super) fn open(path: PathBuf) -> Result<Self, String> {
        let (send, receive) = mpsc::sync_channel(1);
        let source = path.clone();
        std::thread::Builder::new()
            .name("toskcad-dxf-preview".into())
            .spawn(move || {
                let _ = send.send(Drawing::load(&source));
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            path,
            state: State::Reading(receive),
            dismissed: false,
        })
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let State::Reading(rx) = &self.state {
            self.state = match rx.try_recv() {
                Ok(Ok(drawing)) => State::Ready(Box::new(drawing)),
                Ok(Err(message)) => State::Failed(message),
                Err(TryRecvError::Disconnected) => {
                    State::Failed(text("DXF preview stopped").into())
                }
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(32));
                    return;
                }
            };
        }
    }

    fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
        let mut close = ui.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                || i.consume_key(egui::Modifiers::COMMAND, egui::Key::W)
        });
        egui::Panel::top("dxf-header").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(38.);
                if cfg!(target_os = "macos") {
                    ui.add_space(74.);
                }
                let title = ui
                    .heading(text("DXF preview"))
                    .interact(egui::Sense::drag());
                if title.drag_started() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                ui.separator();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close |= icons::compact_button(ui, Icon::Close, "Close preview").clicked();
                    ui.weak(text("Read-only"));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(name.as_ref()).truncate())
                            .on_hover_text(self.path.display().to_string());
                    });
                });
            });
        });
        match &mut self.state {
            State::Ready(drawing) => drawing.show(ui),
            state => {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(ui.available_height() * 0.32);
                        ui.set_max_width(ui.available_width().min(530.));
                        if let State::Failed(error) = state {
                            ui.heading(text("Could not preview this DXF"));
                            egui::ScrollArea::vertical()
                                .max_height(ui.available_height() * 0.6)
                                .show(ui, |ui| {
                                    ui.label(text(error.as_str()));
                                });
                        } else {
                            ui.spinner();
                            ui.label(text("Reading DXF…"));
                        }
                        ui.add_space(12.);
                        close |= ui.button(text("Close preview")).clicked();
                    });
                });
            }
        }
        close
    }
}

impl Drawing {
    fn load(path: &Path) -> Result<Self, String> {
        let bytes = crate::artwork_import::read_artwork_bytes(path)?;
        let preview = dxf::preview(&bytes).map_err(|e| e.to_string())?;
        if preview.artwork.paths.is_empty()
            && preview.labels.is_empty()
            && preview.fills.is_empty()
            && preview.points.is_empty()
        {
            let mut reason = "No visible model-space geometry was found.".to_owned();
            for issue in &preview.artwork.unsupported {
                reason.push_str(&format!("\n{} × {}", issue.count, issue.message));
            }
            return Err(reason);
        }
        let canvas = Canvas::new(&preview)?;
        Ok(Self {
            layers_open: preview.artwork.layers.len() > 1,
            preview,
            canvas,
            hidden: BTreeSet::new(),
        })
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        let layers = &self.preview.artwork.layers;
        egui::Panel::top("dxf-tools").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.set_min_height(34.);
                ui.toggle_value(&mut self.layers_open, text("Layers"));
                ui.separator();
                if ui
                    .add_sized([28., 26.], egui::Button::new("−"))
                    .on_hover_text(text("Zoom out"))
                    .clicked()
                {
                    self.canvas.zoom(0.8);
                }
                ui.monospace(format!("{:.0}%", self.canvas.scale() * 100.));
                if ui
                    .add_sized([28., 26.], egui::Button::new("+"))
                    .on_hover_text(text("Zoom in"))
                    .clicked()
                {
                    self.canvas.zoom(1.25);
                }
                if icons::compact_button(ui, Icon::Fit, "Fit drawing").clicked() {
                    self.canvas.fit();
                }
                ui.separator();
                let b = &self.canvas.bounds;
                let unit = if self.preview.unitless {
                    text("drawing units")
                } else {
                    "mm"
                };
                ui.label(format!(
                    "{:.2} × {:.2} {}",
                    b.max[0] - b.min[0],
                    b.max[1] - b.min[1],
                    unit
                ))
                .on_hover_text(text("Preview bounds"));
                let issues = &self.preview.artwork.unsupported;
                if !issues.is_empty() {
                    ui.menu_button(
                        egui::RichText::new(text("Partial preview"))
                            .color(ui.visuals().warn_fg_color),
                        |ui| {
                            ui.set_max_width(360.);
                            egui::ScrollArea::vertical()
                                .max_height(280.)
                                .show(ui, |ui| {
                                    for issue in issues {
                                        ui.label(format!("{} × {}", issue.count, issue.message));
                                    }
                                });
                        },
                    );
                }
            });
        });
        egui::Panel::bottom("dxf-status").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(text("Drag to pan · Scroll to zoom · Double-click to fit"));
                for note in self
                    .preview
                    .artwork
                    .notes
                    .iter()
                    .skip(usize::from(!self.preview.unitless))
                {
                    ui.separator();
                    ui.weak(text(note));
                }
            });
        });
        if self.layers_open {
            controls::sidebar(ui, egui::Panel::left("dxf-layers")).show(ui, |ui| {
                controls::sidebar_heading(ui, text("Layers"), |ui| {
                    if ui
                        .add_enabled(!self.hidden.is_empty(), egui::Button::new(text("Show all")))
                        .clicked()
                    {
                        self.hidden.clear();
                    }
                });
                egui::ScrollArea::vertical().show_rows(ui, 24., layers.len(), |ui, range| {
                    for layer in &layers[range] {
                        ui.horizontal(|ui| {
                            ui.set_height(24.);
                            let mut visible = !self.hidden.contains(layer);
                            let color = canvas::layer_color(layer, ui.visuals().dark_mode);
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                            if ui
                                .checkbox(&mut visible, egui::RichText::new(layer).color(color))
                                .on_hover_text(layer)
                                .changed()
                            {
                                if visible {
                                    self.hidden.remove(layer);
                                } else {
                                    self.hidden.insert(layer.clone());
                                }
                            }
                        });
                    }
                });
            });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            if !layers.is_empty() && self.hidden.len() == layers.len() {
                ui.centered_and_justified(|ui| {
                    if ui.button(text("Show all layers")).clicked() {
                        self.hidden.clear();
                    }
                });
            } else {
                self.canvas.show(ui, &self.preview, &self.hidden);
            }
        });
    }
}

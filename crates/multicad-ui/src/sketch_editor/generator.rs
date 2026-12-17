//! An editor for explicit script runs. No code runs on open or while typing.
use super::{Actor, Channel, ContentHash, EntityId, Session, SketchEditor, egui};
use crate::{
    localization::{localized_format, text},
    registry::Command,
    viewport::{Scene, SceneBackend, SceneStamp},
};
use multicad_core::{
    commands::{PreparationSnapshot, SessionStamp},
    project_file::ProjectResources,
};
use multicad_script::{Generator, Language, Preview, Script};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    time::Duration,
};

mod external;
struct Job {
    name: String,
    snapshot: PreparationSnapshot,
    channel: Channel,
    target: Option<EntityId>,
    script: Script,
    cancel: Arc<AtomicBool>,
    reply: SyncSender<Result<Preview, String>>,
}

fn worker() -> Result<SyncSender<Job>, String> {
    let (sender, jobs) = mpsc::sync_channel::<Job>(1);
    std::thread::Builder::new()
        .name("multicad-generator".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            while let Ok(job) = jobs.recv() {
                if !job.cancel.load(Ordering::Acquire) {
                    let result = multicad_script::prepare_named(
                        job.snapshot.session(),
                        Actor::local(job.channel),
                        job.target,
                        job.script,
                        job.cancel,
                        Some(&job.name),
                    );
                    // Each run owns a fresh receiver. A cancelled run cannot
                    // publish into its successor, even if it finishes late.
                    let _ = job.reply.try_send(result);
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(sender)
}

struct Running {
    cancel: Arc<AtomicBool>,
    reply: Receiver<Result<Preview, String>>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
struct Candidate {
    preview: Preview,
    hash: ContentHash,
    scene: Option<Arc<Scene>>,
}

pub(crate) struct Editor {
    pub(crate) from_project: bool,
    name: String,
    external: Option<external::External>,
    guard: SessionStamp,
    saved: Vec<Generator>,
    target: Option<EntityId>,
    language: Language,
    code: String,
    inputs: BTreeMap<String, String>,
    worker: SyncSender<Job>,
    running: Option<Running>,
    backend: Box<dyn SceneBackend>,
    resources: ProjectResources,
    generation: u64,
    channel: Channel,
    candidate: Option<Candidate>,
    error: Option<String>,
    notice: Option<&'static str>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.invalidate();
    }
}

impl SketchEditor {
    pub(crate) fn begin_generator(
        &mut self,
        session: &Session,
        backend: Box<dyn SceneBackend>,
        root: Option<std::path::PathBuf>,
        selected: Option<Option<EntityId>>,
    ) -> Result<(), String> {
        if self.has_pending_edits()
            || self.picking
            || self.editing
            || self.measurement.active()
            || self.model_active()
        {
            return Err(
                text("Finish the current tool before opening the script generator.").into(),
            );
        }
        let saved = multicad_script::generators(session.document());
        let selection = self.solid.selected_ids();
        let target = saved
            .iter()
            .find(|g| {
                [g.id, g.body, g.sketch, g.feature]
                    .iter()
                    .any(|id| self.tree_selection.contains(id) || selection.contains(id))
            })
            .map(|g| g.id);
        let target = selected.unwrap_or(target);
        let mut editor = Editor {
            from_project: selected.is_some(),
            name: String::new(),
            external: root.map(|p| external::External::new(p, session.document().id())),
            guard: session.stamp(),
            saved,
            target,
            language: Language::default(),
            code: String::new(),
            inputs: Default::default(),
            worker: worker()?,
            running: None,
            backend,
            resources: Default::default(),
            generation: 0,
            channel: Channel::Ui,
            candidate: None,
            error: None,
            notice: None,
        };
        editor.load(session, target);
        self.generator = Some(editor);
        self.architecture.set_plan(false, &mut self.camera);
        self.solid.clear();
        self.tree_selection.clear();
        Ok(())
    }

    pub(crate) fn apply_generator(
        &mut self,
        session: &mut Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(EntityId, bool), String> {
        let editor = self
            .generator
            .as_mut()
            .ok_or("Open the script generator first")?;
        if !editor.can_apply(session, resources) || editor.channel != channel {
            return Err(text("Run the current script successfully before applying it.").into());
        }
        let back = editor.from_project;
        if let Some(ext) = &editor.external {
            let current = ext.read(editor.language, &editor.code)?;
            if current != editor.code {
                editor.invalidate();
                return Err(
                    text("The editor file changed. Run the script again before applying.").into(),
                );
            }
            ext.save_link(
                editor.candidate.as_ref().unwrap().preview.generator.id,
                &current,
            )?;
        }
        let preview = editor.candidate.take().expect("checked preview").preview;
        session
            .commit(preview.prepared)
            .map_err(|e| e.to_string())?;
        self.tree_selection = std::collections::BTreeSet::from([preview.generator.body]);
        self.generator = None;
        self.fit_requested = true;
        Ok((preview.generator.id, back))
    }
}

impl Editor {
    fn load(&mut self, session: &Session, id: Option<EntityId>) {
        self.invalidate();
        self.target = id;
        let script = self
            .saved
            .iter()
            .find(|g| Some(g.id) == id)
            .map(|g| g.script.clone())
            .unwrap_or_default();
        self.language = script.language;
        self.code = script.source;
        self.inputs = fields(&script.inputs);
        self.name = id
            .and_then(|id| session.document().get(id))
            .map(|e| e.name.clone())
            .unwrap_or_else(|| format!("{} {}", text("Script"), self.saved.len() + 1));
        if let Some(ext) = &mut self.external {
            ext.attach(id, &self.code);
        }
    }

    fn invalidate(&mut self) {
        self.running = None;
        if self.candidate.take().is_some() {
            self.backend.cancel();
        }
        self.error = None;
        self.notice = None;
    }

    fn script(&self) -> Result<Script, String> {
        let mut inputs = BTreeMap::new();
        for (name, value) in &self.inputs {
            let number = value
                .trim()
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(|| {
                    localized_format!(
                        "Enter a number for {name}.",
                        "Eine Zahl für {name} eingeben."
                    )
                })?;
            inputs.insert(name.clone(), number);
        }
        Ok(Script {
            language: self.language,
            source: self.code.clone(),
            inputs,
        })
    }

    pub(crate) fn pending(&self) -> bool {
        self.running.is_some() || self.candidate.as_ref().is_some_and(|c| c.scene.is_none())
    }

    fn current(&self, session: &Session, resources: &ProjectResources) -> bool {
        session.validate_stamp(&self.guard).is_ok()
            && &self.resources == resources
            && self
                .candidate
                .as_ref()
                .is_none_or(|c| session.validate_preview(&c.preview.prepared).is_ok())
    }

    pub(crate) fn can_apply(&self, session: &Session, resources: &ProjectResources) -> bool {
        self.scene(session, resources).is_some()
    }

    pub(super) fn scene(
        &self,
        session: &Session,
        resources: &ProjectResources,
    ) -> Option<Arc<Scene>> {
        let candidate = self.candidate.as_ref()?;
        self.current(session, resources)
            .then(|| candidate.scene.clone())
            .flatten()
    }

    pub(crate) fn run(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        self.invalidate();
        session
            .validate_stamp(&self.guard)
            .map_err(|e| e.to_string())?;
        if let Some(ext) = &mut self.external {
            self.code = ext.read_for_run(self.language, &self.code)?;
        }
        let (reply, result) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        self.worker
            .try_send(Job {
                name: self.name.clone(),
                snapshot: session.preparation_snapshot(),
                channel,
                target: self.target,
                script: self.script()?,
                cancel: cancel.clone(),
                reply,
            })
            .map_err(|_| text("The script worker is busy. Try again.").to_owned())?;
        self.running = Some(Running {
            cancel,
            reply: result,
        });
        self.channel = channel;
        self.resources = resources.clone();
        Ok(())
    }

    fn stamp(&self, session: &Session) -> SceneStamp {
        SceneStamp {
            document: session.document().id(),
            revision: session.revision(),
            generation: self.generation,
        }
    }

    fn poll(&mut self, session: &Session, resources: &ProjectResources) -> Result<bool, String> {
        if (self.running.is_some() || self.candidate.is_some()) && !self.current(session, resources)
        {
            return Err(text("The project changed. Reopen the script generator.").into());
        }
        if let Some(run) = &self.running {
            let preview = match run.reply.try_recv() {
                Ok(result) => result?,
                Err(TryRecvError::Empty) => return Ok(false),
                Err(TryRecvError::Disconnected) => {
                    return Err(text("Script worker stopped.").into());
                }
            };
            self.running = None;
            session
                .validate_preview(&preview.prepared)
                .map_err(|e| e.to_string())?;
            self.inputs = fields(&preview.generator.script.inputs);
            let hash = ContentHash::document(preview.prepared.document())?;
            self.generation = self
                .generation
                .checked_add(1)
                .ok_or("Script generation limit reached")?;
            self.backend.request_evaluation(
                preview.prepared.document(),
                resources,
                self.stamp(session),
                &Default::default(),
            )?;
            self.candidate = Some(Candidate {
                preview,
                hash,
                scene: None,
            });
        }
        let stamp = self.stamp(session);
        if let Some(candidate) = &mut self.candidate
            && candidate.scene.is_none()
        {
            while let Some(reply) = self.backend.poll() {
                if reply.stamp != stamp {
                    continue;
                }
                let scene = reply.result?;
                if scene.stamp() != stamp
                    || !scene.is_full_model()
                    || scene
                        .model_evaluation()
                        .is_none_or(|info| info.source_hash != candidate.hash)
                    || scene
                        .native_instance_bounds(candidate.preview.generator.body)
                        .is_none()
                {
                    return Err(text("The generated body could not be verified.").into());
                }
                candidate.scene = Some(scene);
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn fail(&mut self, reason: String) {
        self.invalidate();
        self.error = Some(reason);
    }
}
fn fields(inputs: &BTreeMap<String, f64>) -> BTreeMap<String, String> {
    inputs
        .iter()
        .map(|(key, value)| (key.clone(), value.to_string()))
        .collect()
}

impl Editor {
    fn target_name(&self, session: &Session, id: Option<EntityId>) -> String {
        if let Some((index, generator)) = self
            .saved
            .iter()
            .enumerate()
            .find(|(_, g)| Some(g.id) == id)
            && let Some(part) = session.document().get(generator.id)
        {
            format!("{} · {}", index + 1, part.name)
        } else {
            text("New generator").into()
        }
    }

    fn source(&mut self, ui: &mut egui::Ui, session: &Session) {
        if !self.saved.is_empty() {
            let mut selected = self.target;
            egui::ComboBox::from_id_salt("saved-generators")
                .selected_text(self.target_name(session, selected))
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut selected, None, text("New generator"));
                    for generator in &self.saved {
                        let id = Some(generator.id);
                        ui.selectable_value(&mut selected, id, self.target_name(session, id));
                    }
                });
            if selected != self.target {
                self.load(session, selected);
            }
        }
        let label = ui.label(text("Script name"));
        let mut edited = ui
            .add(crate::controls::inspector_text_edit(&mut self.name).desired_width(f32::INFINITY))
            .labelled_by(label.id)
            .changed();
        if let Some(ext) = &mut self.external {
            match ext.show(ui, self.target, self.language, &self.code) {
                Ok(change) => edited |= change,
                Err(message) => self.fail(message),
            }
        }
        let linked = self.external.as_ref().is_some_and(|ext| ext.linked());
        ui.add_enabled_ui(!linked, |ui| {
            ui.horizontal_wrapped(|ui| {
                let previous = self.language;
                ui.selectable_value(&mut self.language, Language::TypeScript, "TypeScript");
                ui.selectable_value(&mut self.language, Language::JavaScript, "JavaScript");
                if previous != self.language {
                    let js = multicad_script::EXAMPLE.replace(": number", "");
                    if self.code == multicad_script::EXAMPLE || self.code == js {
                        self.code = if self.language == Language::JavaScript {
                            js
                        } else {
                            multicad_script::EXAMPLE.into()
                        };
                    }
                    edited = true;
                }
                if ui
                    .button(text("Copy declarations"))
                    .on_hover_text("toskcad.d.ts")
                    .clicked()
                {
                    ui.ctx().copy_text(multicad_script::DECLARATIONS.to_owned());
                    self.notice = Some("Copied toskcad.d.ts");
                }
            });
            let caption = ui.label(text("Source code"));
            egui::ScrollArea::both()
                .id_salt("script-source")
                .max_height((ui.available_height() * 0.55).clamp(125., 248.))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    edited |= ui
                        .add(
                            egui::TextEdit::multiline(&mut self.code)
                                .id_salt(("script", self.target))
                                .code_editor()
                                .desired_rows(9)
                                .desired_width(ui.available_width()),
                        )
                        .labelled_by(caption.id)
                        .changed();
                });
        });
        if self.inputs.is_empty() {
            ui.small(text("Run the script to preview the plate and show its named inputs. Dimensions are in mm."));
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.strong(text("Named inputs"));
                if ui.button(text("Use script defaults")).clicked() {
                    self.inputs.clear();
                    edited = true;
                }
            });
            ui.columns(2, |cols| {
                for (i, (name, value)) in self.inputs.iter_mut().enumerate() {
                    let col = &mut cols[i % 2];
                    let label = col.label(name);
                    edited |= col
                        .add(
                            crate::controls::inspector_text_edit(value)
                                .id_salt(("script-input", self.target, name))
                                .desired_width(f32::INFINITY),
                        )
                        .labelled_by(label.id)
                        .changed();
                }
            });
        }
        if edited {
            self.invalidate();
        }
    }

    pub(crate) fn take_browse(&mut self) -> bool {
        self.external
            .as_mut()
            .is_some_and(|e| std::mem::take(&mut e.browse))
    }
    pub(crate) fn set_editor(&mut self, path: &std::path::Path) -> Result<(), String> {
        self.external
            .as_mut()
            .ok_or("No script workspace")?
            .select_editor(path)
    }
    pub(crate) fn window(
        &mut self,
        ctx: &egui::Context,
        session: &Session,
        resources: &ProjectResources,
    ) -> Option<Command> {
        let mut command = None;
        let mut open = true;
        let area = ctx.content_rect().shrink(12.);
        let size = egui::vec2(460., 610.).min(area.size());
        egui::Window::new(text("Script generator"))
            .id(egui::Id::new(("script-generator", session.document().id())))
            .open(&mut open)
            .collapsible(false)
            .default_size(size)
            .default_pos(egui::pos2(
                area.right() - size.x,
                area.center().y - size.y / 2.,
            ))
            .max_size(area.size())
            .show(ctx, |ui| {
                crate::theme::sidebar_buttons(ui);
                ui.columns(3, |cols| {
                    let size = egui::vec2(cols[0].available_width(), 30.);
                    let running = self.pending();
                    let run = text(if running { "Cancel run" } else { "Run script" });
                    if cols[0]
                        .add_sized(size, egui::Button::new(run).truncate())
                        .clicked()
                    {
                        if running {
                            self.invalidate();
                            self.notice = Some("Run cancelled. The project is unchanged.");
                        } else {
                            command = Some(Command::Preview);
                        }
                    }
                    let apply = egui::Button::new(
                        egui::RichText::new(text("Apply")).color(egui::Color32::WHITE),
                    )
                    .fill(crate::registry::Mode::Model.color())
                    .truncate();
                    if cols[1]
                        .add_enabled_ui(self.can_apply(session, resources), |ui| {
                            ui.add_sized(size, apply)
                        })
                        .inner
                        .clicked()
                    {
                        command = Some(Command::Apply);
                    }
                    let discard = egui::Button::new(
                        egui::RichText::new(text("Discard"))
                            .color(egui::Color32::from_rgb(24, 33, 46)),
                    )
                    .fill(egui::Color32::WHITE)
                    .truncate();
                    if cols[2].add_sized(size, discard).clicked() {
                        command = Some(Command::Discard);
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("generator-content")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if let Some(error) = &self.error {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                        } else if self.pending() {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(text(if self.running.is_some() {
                                    "Running script…"
                                } else {
                                    "Checking generated geometry…"
                                }));
                            });
                        } else if let Some(candidate) = &self.candidate {
                            ui.label(text(
                                "Preview ready. Apply to save the script and geometry.",
                            ));
                            for message in &candidate.preview.messages {
                                ui.monospace(message);
                            }
                        }
                        if let Some(message) = self.notice {
                            ui.small(text(message));
                        }
                        self.source(ui, session);
                    });
            });
        if !open {
            return Some(Command::Discard);
        }
        if self.pending() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        command
    }
}

impl SketchEditor {
    pub(super) fn poll_generator(&mut self, session: &Session, resources: &ProjectResources) {
        if let Some(editor) = &mut self.generator {
            match editor.poll(session, resources) {
                Ok(ready) => self.fit_requested |= ready,
                Err(reason) => editor.fail(reason),
            }
        }
    }
}

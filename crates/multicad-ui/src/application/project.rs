//! Project overview, parameter table and shared material definitions.
use super::*;
pub(super) const PARAMETERS_TAB: usize = 1;
pub(super) const MATERIALS_TAB: usize = 2;
pub(super) const PROJECT_EXPORT_TAB: usize = 3;
const TABLE_MIN_WIDTH: f32 = 760.;
#[cfg(test)]
mod tests;
impl Application {
    pub(super) fn project_switcher(&self, ui: &mut egui::Ui) -> Option<usize> {
        let title = self.current().display_name();
        let count = self.projects.len();
        let title_limit = if ui.ctx().content_rect().width() < 1150. {
            13
        } else {
            22
        };
        let mut chars = title.chars();
        let mut label: String = chars.by_ref().take(title_limit).collect();
        if chars.next().is_some() {
            label.push('…');
        }
        if count > 1 {
            label.push_str(&crate::localization::localized_format!(
                "  ·  {count} open",
                "  ·  {count} offen"
            ));
        }
        if self.current().dirty() {
            label.push_str("  •");
        }
        let chevron = ui.id().with("project-switcher-chevron");
        let button = egui::Button::new(egui::RichText::new(label).strong())
            .frame(false)
            .right_text(egui::Atom::custom(chevron, egui::vec2(22., 14.)))
            .min_size(egui::vec2(0., 26.))
            .atom_ui(ui);
        if let Some(rect) = button.rect(chevron) {
            icons::paint_sized(
                ui,
                Icon::ArrowDown,
                rect.center() + egui::vec2(3., 0.),
                ui.visuals().text_color(),
                13.,
            );
        }
        let switcher = button.response;
        let accessible = crate::localization::localized_format!(
            "Switch project. Active project {title}. {count} open",
            "Projekt wechseln. Aktives Projekt: {title}. Geöffnete Projekte: {count}"
        );
        switcher
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &accessible));
        let mut chosen = None;
        egui::Popup::menu(&switcher).show(|ui| {
            ui.strong(crate::localization::text("Open projects"));
            egui::ScrollArea::vertical()
                .max_height(280.)
                .show(ui, |ui| {
                    for (index, project) in self.projects.iter().enumerate() {
                        let name = project.display_name();
                        let label = if project.dirty() {
                            format!("{name}  •")
                        } else {
                            name.into_owned()
                        };
                        let option = ui.selectable_label(index == self.active, label);
                        let option = if let Some(path) = &project.path {
                            option.on_hover_text(path.display().to_string())
                        } else {
                            option
                        };
                        if option.clicked() {
                            chosen = Some(index);
                            ui.close();
                        }
                    }
                });
        });
        switcher.on_hover_text(accessible);
        chosen
    }

    fn project_action_help(&self, command: Command, label: &str, ctx: &egui::Context) -> String {
        let hint = self.command_help(command, label, ctx);
        if self.current().sketch.material_library().dirty() {
            return format!(
                "{hint}\n{}",
                match command {
                    Command::Apply =>
                        "Apply the current shared definition after a matching native preview.",
                    Command::Discard =>
                        "Discard the material/stock draft; the document stays unchanged.",
                    Command::Preview =>
                        "Check the draft and all dependent geometry with the native kernel.",
                    _ => "Apply or discard the definition draft before using history.",
                }
            );
        }
        let explanation = if self.enabled(command) {
            match command {
                Command::Apply => "Apply parameter and file-information edits together.",
                Command::Discard => "Restore the committed parameters and file information.",
                Command::Preview => "Validate the draft without applying it.",
                _ => "",
            }
        } else if self.file_busy() || self.file_action.is_some() {
            "Finish the current file operation first."
        } else {
            match command {
                Command::Undo | Command::Redo if self.current().pending_edits() => {
                    "Apply or discard pending edits before using history."
                }
                Command::Undo => "There is no earlier transaction to undo.",
                Command::Redo => "There is no later transaction to redo.",
                Command::Apply if self.current().editor.dirty() => {
                    "Resolve the current draft error before applying."
                }
                _ => "There are no unapplied Project edits.",
            }
        };
        if explanation.is_empty() {
            hint
        } else {
            format!("{hint}\n{explanation}")
        }
    }
    pub(super) fn project_tab_index(&self) -> usize {
        if self.mode == Mode::Export {
            PROJECT_EXPORT_TAB
        } else {
            self.tab
        }
    }

    pub(super) fn project_tab_blocked(&self, index: usize) -> bool {
        index != self.project_tab_index()
            && !self.only_parameter_rows_pending()
            && if self.mode == Mode::Export || matches!(index, MATERIALS_TAB | PROJECT_EXPORT_TAB) {
                if self.mode == Mode::Parameters && self.tab == 0 {
                    self.current().pending_non_metadata_edits()
                } else {
                    self.current().pending_edits()
                }
            } else {
                self.current().sketch.material_library().dirty()
            }
    }

    pub(super) fn select_project_tab(&mut self, index: usize) {
        if index == self.project_tab_index() || self.project_tab_blocked(index) {
            return;
        }
        if self.guard_parameter_leave(super::parameter_leave::ParameterLeave::Tab(index)) {
            return;
        }
        if self.mode == Mode::Parameters && self.tab == 0 {
            let project = self.current_mut();
            if let Err(error) = project.editor.commit_file_info(&mut project.session) {
                self.message = error;
                self.message_error = true;
                return;
            }
        }
        match index {
            PROJECT_EXPORT_TAB => self.execute(Command::Mode(Mode::Export), &[], Channel::Ui),
            MATERIALS_TAB => self.execute(Command::Extension("materials"), &[], Channel::Ui),
            _ => {
                if self.mode == Mode::Export {
                    self.execute(Command::Mode(Mode::Parameters), &[], Channel::Ui);
                }
                if self.mode == Mode::Parameters {
                    self.tab = index;
                }
            }
        }
    }

    pub(super) fn project_tabs(&mut self, ui: &mut egui::Ui) {
        let (selected, _) = egui::Panel::top("project-tabs")
            .exact_size(RIBBON_TAB_STRIP)
            .frame(egui::Frame::new())
            .show(ui, |ui| self.workspace_tab_bar(ui))
            .inner;
        if let Some(index) = selected {
            self.select_project_tab(index);
        }
        if self.mode == Mode::Export {
            self.project_export_ribbon(ui);
            return;
        }
        if self.tab == PARAMETERS_TAB {
            self.project_ribbon(ui, PARAMETERS_TAB, "project-parameter-ribbon");
            return;
        }
        if self.tab == MATERIALS_TAB {
            self.project_ribbon(ui, MATERIALS_TAB, "project-material-ribbon");
        } else {
            let command = Command::Mode(Mode::Model);
            if let Some((message, error)) = self.current_mut().exchange.take_notice() {
                self.message = message;
                self.message_error = error;
            }
            let (start, export) = egui::Panel::top("project-general-header")
                .exact_size(project_ribbon_height())
                .frame(egui::Frame::new().fill(crate::theme::PANEL))
                .show(ui, |ui| {
                    crate::theme::sidebar_buttons(ui);
                    let gap = 10.;
                    let width = ((ui.available_width() - gap) * 0.5).clamp(0., 176.);
                    let group = egui::Rect::from_center_size(
                        ui.max_rect().center(), egui::vec2(2. * width + gap, 36.),
                    );
                    let bounds = |left| egui::Rect::from_min_size(
                        egui::pos2(left, group.top()), egui::vec2(width, group.height()),
                    );
                    let enabled = self.enabled(command);
                    let start = ui.scope_builder(
                        egui::UiBuilder::new()
                            .id_salt("start-modeling")
                            .max_rect(bounds(group.left())),
                        |ui| {
                            controls::centered_action(
                                ui,
                                "Start Modeling",
                                enabled,
                                ui.visuals().selection.bg_fill,
                            )
                            .on_disabled_hover_text(crate::localization::text(
                                "Finish editing the project details first",
                            ))
                        },
                    ).inner;
                    let blocker = self.export_archive_blocker();
                    let export = ui.scope_builder(
                        egui::UiBuilder::new()
                            .id_salt("export-all")
                            .max_rect(bounds(group.left() + width + gap)),
                        |ui| {
                            let label = crate::localization::localized_format!("Export all", "Alles exportieren");
                            controls::centered_action(
                                ui,
                                &label,
                                blocker.is_none(),
                                ui.visuals().widgets.inactive.weak_bg_fill,
                            )
                            .on_hover_text(crate::localization::text(
                                "Collect saved exports, print plates, and drawing PDFs in one ZIP",
                            ))
                            .on_disabled_hover_text(crate::localization::text(blocker.unwrap_or_default()))
                        },
                    ).inner;
                    controls::register_workspace_entry(ui, [&start, &export].into_iter()
                        .find(|response| response.enabled()).map(|r| r.id));
                    (start.clicked(), export.clicked())
                })
                .inner;
            if start {
                self.execute(command, &[], Channel::Ui);
                ui.ctx().request_repaint();
            }
            if export {
                if let Err(message) = self.begin_export_archive_dialog() {
                    self.message = message;
                    self.message_error = true;
                }
                ui.ctx().request_repaint();
            }
        }
    }

    fn export_archive_blocker(&self) -> Option<&'static str> {
        let project = self.current();
        if project.exchange.archive_pending() {
            Some("Export ZIP is still being built")
        } else if self.file_busy() || self.file_action.is_some() {
            Some("Finish the current file operation first")
        } else if project.pending_edits() || project.exchange.pending() {
            Some("Apply or discard edits and finish current exports first")
        } else if !crate::exchange::ExportWorkspace::has_archive_outputs(project.session.document())
        {
            Some("Add a saved export or drawing first")
        } else if self.file_picker.is_none() || !project.exchange.has_backend() {
            Some("Native ZIP export is unavailable")
        } else {
            None
        }
    }

    pub(super) fn begin_export_archive_dialog(&mut self) -> Result<(), String> {
        if let Some(message) = self.export_archive_blocker() {
            return Err(message.into());
        }
        self.file_action = Some(FileAction::ExportArchive);
        self.file_document = Some(self.current().local_id);
        self.file_path.clear();
        self.picker_started = false;
        self.replacement = None;
        Ok(())
    }

    pub(super) fn write_export_archive(&mut self, mut path: PathBuf) -> Result<(), String> {
        if self.file_document != Some(self.current().local_id) {
            return Err("Return to the project that opened the ZIP dialog".into());
        }
        let project = self.current_mut();
        if project.pending_edits() {
            return Err("Apply or discard pending edits before exporting".into());
        }
        if path.extension().is_none() {
            path.set_extension("zip");
        }
        project.exchange.start_archive(&project.session, &path)?;
        self.file_action = None;
        self.file_document = None;
        self.message = "Building export ZIP…".into();
        self.message_error = false;
        Ok(())
    }

    /// Parameters and Materials draw their ribbon like Export: the same tiles,
    /// margins and height on every Project tab.
    fn project_ribbon(&mut self, ui: &mut egui::Ui, index: usize, id: &'static str) {
        let tab = &self.registry.workspace(Mode::Parameters).tabs[index];
        let command = egui::Panel::top(id)
            .exact_size(project_ribbon_height())
            .frame(
                egui::Frame::new()
                    .fill(Color32::BLACK)
                    .inner_margin(egui::Margin {
                        left: crate::theme::GUTTER,
                        right: crate::theme::GUTTER,
                        top: 0,
                        bottom: RIBBON_BOTTOM_PAD as i8,
                    }),
            )
            .show(ui, |ui| {
                let ctx = ui.ctx().clone();
                crate::ribbon_ui::show_selectable(
                    ui,
                    &self.registry,
                    Mode::Parameters,
                    tab,
                    false,
                    |command| self.enabled(command),
                    |command, label| self.project_action_help(command, label, &ctx),
                    |_| false,
                )
            })
            .inner;
        if let Some(command) = command {
            self.execute(command, &[], Channel::Ui);
            ui.ctx().request_repaint();
        }
    }

    pub fn set_script_root(&mut self, root: PathBuf) {
        self.script_root = Some(root);
    }

    fn scripts(&mut self, ui: &mut egui::Ui) {
        use crate::localization::text;
        let p = self.current_mut();
        let doc = p.session.document();
        let scripts = multicad_script::generators(doc);
        if !scripts.iter().any(|g| Some(g.id) == p.selected_script) {
            p.selected_script = scripts.first().map(|g| g.id);
        }
        ui.label(text("Run a script to preview its geometry. Apply saves the source and inputs with the project."));
        ui.add_space(12.);
        for g in &scripts {
            let Some(entity) = doc.get(g.id) else {
                continue;
            };
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut p.selected_script, Some(g.id), &entity.name);
                ui.weak(format!("{:?}", g.script.language));
                for (key, value) in &g.script.inputs {
                    ui.small(format!("{key} = {value}"));
                }
            });
        }
        let selected = p.selected_script;
        ui.add_space(12.);
        let mut open = false;
        let mut run = false;
        ui.horizontal_wrapped(|ui| {
            if ui.button(text("Add script")).clicked() {
                p.selected_script = None;
                open = true;
            }
            if selected.is_some() {
                open |= ui.button(text("Edit script")).clicked();
                run = ui.button(text("Run script")).clicked();
            }
        });
        if open || run {
            self.execute(Command::Extension("script-generator"), &[], Channel::Ui);
            if run && self.current().sketch.generator.is_some() {
                self.execute(Command::Preview, &[], Channel::Ui);
            }
            ui.ctx().request_repaint();
        }
    }

    fn project_overview(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        crate::controls::sidebar(ui, egui::Panel::left("project-details"))
            .frame(
                egui::Frame::new()
                    .fill(crate::theme::PANEL)
                    .inner_margin(crate::theme::SIDEBAR_MARGIN),
            )
            .show(ui, |ui| {
                crate::theme::sidebar_buttons(ui);
                egui::ScrollArea::vertical()
                    .id_salt("project-details-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.parameters_sidebar(ui));
            });
        egui::Frame::new().inner_margin(crate::theme::CONTENT_MARGIN).show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("project-contents")
                .show(ui, |ui| {
                    ui.horizontal(|ui|{
                        let selected=&mut self.current_mut().scripts_view;
                        ui.selectable_value(selected,false,crate::localization::text("Project Contents"));
                        ui.selectable_value(selected,true,crate::localization::text("Scripts"));
                    });
                    ui.separator();
                    if self.current().scripts_view { self.scripts(ui);return; }
                    let doc = self.current().session.document();
                    let (mut parts, mut assemblies, mut instances, mut sketches) = (0, 0, 0, 0);
                    for entity in doc.entities() {
                        match entity.data {
                            EntityData::Part { .. } => parts += 1,
                            EntityData::Assembly { .. } => assemblies += 1,
                            EntityData::Instance { .. } => instances += 1,
                            EntityData::Sketch { .. } => sketches += 1,
                            _ => {}
                        }
                    }
                    for (mode, title) in [(Mode::Model, "Model"), (Mode::Motion, "Simulation"), (Mode::Drawings, "Drawings")] {
                        contents_section(ui, title, |ui| {
                            let command = Command::Mode(mode);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add_enabled(self.enabled(command), egui::Button::new(crate::localization::localized_format!("Open {title}", "{title} öffnen")).small()).clicked() {
                                    action = Some(command);
                                }
                            });
                        });
                        match mode {
                            Mode::Model if parts + assemblies + instances + sketches == 0 => {
                                ui.label(crate::localization::text("No model geometry or sketches yet."));
                            }
                            Mode::Model => {
                                ui.horizontal_wrapped(|ui| {
                                    for (label, count) in [("Parts", parts), ("Assemblies", assemblies), ("Instances", instances), ("Sketches", sketches)] {
                                        egui::Frame::new().fill(ui.visuals().faint_bg_color).corner_radius(5)
                                            .inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.monospace(count.to_string());
                                                    ui.label(label);
                                                });
                                            });
                                    }
                                });
                            }
                            Mode::Motion => {
                                for (type_id, category, empty) in [
                                    (multicad_core::model::MOTION_STUDY_TYPE, "Saved motion study", "No saved motion studies"),
                                    (multicad_core::model::NAMED_POSE_TYPE, "Saved pose", "No saved poses"),
                                ] {
                                    let mut entries = doc.entities().filter(|entity| {
                                        matches!(&entity.data, EntityData::Extension { definition, .. }
                                            if definition.type_id == type_id)
                                    }).peekable();
                                    if entries.peek().is_none() {
                                        ui.weak(empty);
                                    }
                                    for entry in entries {
                                        contents_row(ui, &entry.name, |ui| { ui.small(category); });
                                    }
                                }
                            }
                            Mode::Drawings => {
                                let mut books = multicad_core::drawings::books(doc).filter_map(|id| doc.get(id)).peekable();
                                if books.peek().is_none() {
                                    ui.weak(crate::localization::text("No drawings yet."));
                                }
                                for book in books {
                                    contents_row(ui, &book.name, |ui| {
                                        match multicad_core::drawings::read(doc, book.id) {
                                            Ok(drawing) => {
                                                let count = drawing.pages.len();
                                                let label = if count == 1 { "1 sheet".into() } else { format!("{count} sheets") };
                                                egui::CollapsingHeader::new(label)
                                                    .id_salt(book.id).show(ui, |ui| {
                                                        for page in &drawing.pages {
                                                            ui.small(format!("{} · {}", page.number, page.info.title));
                                                        }
                                                    });
                                            }
                                            Err(error) => { ui.colored_label(Color32::LIGHT_RED, crate::localization::feedback(error.to_string())); }
                                        }
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                    self.project_render_controls(ui);
                });
        });
        if let Some(action) = action {
            self.execute(action, &[], Channel::Ui);
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn project_workspace(&mut self, ui: &mut egui::Ui) {
        if self.tab == 0 {
            self.project_overview(ui);
            return;
        }
        if self.tab == MATERIALS_TAB {
            let project = self.current_mut();
            let editable = !project.editor.dirty();
            let revision = project.session.revision();
            let library = project.sketch.material_library_mut();
            let was_pending = library.pending();
            let start_material = library.show_inline_with_start(
                ui,
                &mut project.session,
                &project.resources,
                editable,
            );
            if project.session.revision() != revision {
                project.editor.reload(&project.session);
                self.message = "Shared definition applied".into();
                self.message_error = false;
                ui.ctx().request_repaint();
            } else if was_pending && !library.pending() {
                let error = library.error().map(str::to_owned);
                self.message_error = error.is_some();
                self.message = error.unwrap_or_else(|| "Definition checked".into());
                ui.ctx().request_repaint();
            }
            if start_material {
                self.execute(Command::Extension("new-material"), &[], Channel::Ui);
                ui.ctx().request_repaint();
            }
            return;
        }
        let project = self.current_mut();
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: crate::theme::SIDEBAR_MARGIN,
                right: crate::theme::SIDEBAR_MARGIN,
                top: crate::theme::SIDEBAR_MARGIN,
                bottom: 8,
            })
            .show(ui, |ui| {
                // Keep the table's horizontal overflow in the central viewport.
                project
                    .editor
                    .show_with_min_table_width(ui, &project.session, TABLE_MIN_WIDTH);
            });
    }
}

pub(super) fn project_ribbon_height() -> f32 {
    crate::ribbon_ui::workspace_tool_height() + RIBBON_BOTTOM_PAD
}

pub(super) fn contents_section(
    ui: &mut egui::Ui,
    title: &str,
    actions: impl FnOnce(&mut egui::Ui),
) {
    ui.add_space(14.);
    ui.separator();
    ui.add_space(6.);
    ui.horizontal(|ui| {
        ui.strong(title);
        actions(ui);
    });
}

pub(super) fn contents_row(ui: &mut egui::Ui, name: &str, details: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .corner_radius(5)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.strong(name);
            details(ui);
        });
}

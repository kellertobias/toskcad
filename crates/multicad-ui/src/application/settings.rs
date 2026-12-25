//! Application Settings window (CAD-187): default length unit and workbench
//! visibility/order. Settings are user-local preferences, never project data.
use super::*;
use crate::controls;
use crate::localization::{Language, LanguagePreference, message, text};
use crate::preferences::{
    ALWAYS_VISIBLE, LengthUnit, PreferenceStore, PreferenceWorker, Preferences,
    SCALE_STEP_PERCENT_RANGE, UI_SCALE_RANGE,
};

pub(super) fn window_layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Middle, egui::Id::new("application-settings"))
}

fn reveal_focus(ui: &egui::Ui, response: &egui::Response) {
    if response.gained_focus() && !ui.clip_rect().contains_rect(response.rect) {
        response.scroll_to_me(None);
    }
}

fn preference_group(
    ui: &mut egui::Ui,
    title: &str,
    help: Option<&str>,
    fields: impl FnOnce(&mut egui::Ui),
) {
    let frame = egui::Frame::group(ui.style()).inner_margin(10.);
    let width = (controls::inspector_width(ui) - frame.total_margin().sum().x).max(0.);
    frame.show(ui, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 6.;
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(text(title)).size(16.).strong());
            if let Some(help) = help {
                controls::inspector_help(ui, title, text(title), text(help));
            }
        });
        fields(ui);
    });
}

fn ui_scale(ui: &mut egui::Ui, draft: &mut Preferences) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(text("UI scale"));
        let percent = &mut draft.ui_scale_percent;
        let scale = egui::ComboBox::from_id_salt("ui-scale")
            .width(86.)
            .selected_text(format!("{percent}%"))
            .show_ui(ui, |ui| {
                for value in UI_SCALE_RANGE.step_by(5) {
                    let option = ui.selectable_value(percent, value, format!("{value}%"));
                    if *percent == value && ui.is_sizing_pass() {
                        option.scroll_to_me(Some(egui::Align::Center));
                    }
                }
            })
            .response
            .labelled_by(label.id);
        reveal_focus(ui, &scale);
        let reset = ui.add_enabled(*percent != 100, egui::Button::new(text("Reset to 100%")));
        if reset.clicked() {
            *percent = 100;
        }
        reveal_focus(ui, &reset);
    });
}

fn scale_step(ui: &mut egui::Ui, draft: &mut Preferences) {
    let title = "Scale step";
    let label = ui.horizontal_wrapped(|ui| {
        let label = ui.label(text(title));
        controls::inspector_help(ui, title, text(title), text("Choose a step from 1% to 100%. The default is 10%. With a 10% step, a factor of 1.0 can step to 0.9 or 1.1."));
        label
    }).inner;
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size = egui::vec2(60., 24.);
        let response = ui
            .add(
                egui::DragValue::new(&mut draft.scale_step_percent).range(SCALE_STEP_PERCENT_RANGE),
            )
            .labelled_by(label.id);
        reveal_focus(ui, &response);
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_description(text("Percentage step"))
        });
        ui.label(
            egui::RichText::new("%")
                .text_style(ui.style().drag_value_text_style.clone())
                .weak(),
        );
    });
    ui.label(text("Hold Shift while dragging a Scale handle to use this step. Release Shift for continuous scaling."));
}

fn workbench_preferences(
    ui: &mut egui::Ui,
    draft: &mut Preferences,
    registry: &Registry,
    active_mode: Mode,
    error: &mut Option<String>,
) {
    ui.label(message("Ribbon visibility and order change immediately. {common} always stays visible. Tools from hidden workbenches stay available from Find a tool and command entry.", &[ ("common", text(ALWAYS_VISIBLE)) ]));
    for mode in Mode::ALL
        .into_iter()
        .filter(|mode| *mode != Mode::Parameters)
    {
        let section = egui::CollapsingHeader::new(mode.display_title())
            .id_salt(mode.title())
            .default_open(mode == active_mode)
            .show(ui, |ui| {
                let order = draft.order(registry, mode);
                let last = order.len().saturating_sub(1);
                for (position, (index, visible)) in order.into_iter().enumerate() {
                    let title = registry.workspace(mode).tabs[index].title;
                    ui.horizontal(|ui| {
                        let mut shown = visible;
                        let locked = title == crate::preferences::required_workbench(mode);
                        let response = ui
                            .add_enabled(!locked, egui::Checkbox::new(&mut shown, text(title)))
                            .on_hover_text(message(
                                "Show {mode} › {tab} in the ribbon",
                                &[("mode", mode.display_title()), ("tab", text(title))],
                            ))
                            .on_disabled_hover_text(message(
                                "{tab} always stays visible",
                                &[("tab", text(title))],
                            ));
                        reveal_focus(ui, &response);
                        if response.changed()
                            && let Err(e) = draft.set_visible(mode, title, shown)
                        {
                            *error = Some(e);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let values = [("mode", mode.display_title()), ("tab", text(title))];
                            let later = message("Move {tab} later in {mode}", &values);
                            let earlier = message("Move {tab} earlier in {mode}", &values);
                            let down = ui
                                .add_enabled_ui(position < last, |ui| {
                                    crate::icons::compact_button(
                                        ui,
                                        crate::icons::Icon::ArrowDown,
                                        &later,
                                    )
                                })
                                .inner;
                            let up = ui
                                .add_enabled_ui(position > 0, |ui| {
                                    crate::icons::compact_button(
                                        ui,
                                        crate::icons::Icon::ArrowUp,
                                        &earlier,
                                    )
                                })
                                .inner;
                            reveal_focus(ui, &down);
                            reveal_focus(ui, &up);
                            let delta = if up.clicked() {
                                -1
                            } else if down.clicked() {
                                1
                            } else {
                                0
                            };
                            if delta != 0
                                && let Err(e) = draft.move_workbench(mode, title, delta)
                            {
                                *error = Some(e);
                            }
                        });
                    });
                }
            });
        reveal_focus(ui, &section.header_response);
    }
}

impl Application {
    // Handle egui's standard zoom shortcuts here so a restart or monitor change
    // keeps the user's relative scale. Never change the model camera or units.
    pub(super) fn update_ui_scale(&mut self, ctx: &egui::Context) {
        use egui::gui_zoom::kb_shortcuts::{ZOOM_IN, ZOOM_IN_SECONDARY, ZOOM_OUT, ZOOM_RESET};
        let percent = self.preferences.ui_scale_percent;
        let next = ctx.input_mut(|input| {
            if input.consume_shortcut(&ZOOM_RESET) {
                100
            } else if input.consume_shortcut(&ZOOM_OUT) {
                percent - 5
            } else if input.consume_shortcut(&ZOOM_IN) || input.consume_shortcut(&ZOOM_IN_SECONDARY)
            {
                percent + 5
            } else {
                percent
            }
        });
        if next != percent {
            let mut changed = self.preferences.clone();
            changed.ui_scale_percent = next;
            self.apply_preferences(changed);
        }
        let scale = self.preferences.ui_scale_percent;
        if scale != self.applied_ui_scale {
            self.applied_ui_scale = scale;
            ctx.set_zoom_factor(f32::from(scale) / 100.);
        }
    }

    /// Load persisted preferences now (a small bounded file) and write later
    /// changes through a background worker. A load failure keeps defaults
    /// and reports the reason in Settings.
    pub fn set_preference_store(&mut self, mut store: Box<dyn PreferenceStore>) {
        match store.load() {
            Ok(Some(mut preferences)) => match preferences.validate() {
                Ok(()) => {
                    preferences.normalize(&self.registry);
                    self.install_preferences(preferences);
                }
                Err(error) => self.preference_error = Some(error),
            },
            Ok(None) => {}
            Err(error) => self.preference_error = Some(error),
        }
        match PreferenceWorker::new(store) {
            Ok(worker) => self.preference_worker = Some(worker),
            Err(error) => self.preference_error = Some(error),
        }
    }
    pub fn preferences(&self) -> &Preferences {
        &self.preferences
    }
    pub fn set_system_language(&mut self, language: Language) {
        self.system_language = language;
    }
    pub fn language(&self) -> Language {
        self.preferences.language.resolve(self.system_language)
    }
    /// Apply a changed preference set to navigation and display and persist it.
    pub fn apply_preferences(&mut self, mut preferences: Preferences) {
        preferences.normalize(&self.registry);
        if preferences == self.preferences {
            return;
        }
        self.install_preferences(preferences);
        if let Some(worker) = &self.preference_worker
            && let Err(error) = worker.save(&self.preferences)
        {
            self.preference_error = Some(error);
        }
    }
    fn install_preferences(&mut self, preferences: Preferences) {
        let hidden_active = !preferences.is_visible(&self.registry, self.mode, self.tab)
            && self
                .preferences
                .is_visible(&self.registry, self.mode, self.tab);
        self.preferences = preferences;
        crate::preferences::set_length_unit(self.preferences.length_unit);
        crate::preferences::set_scale_step_percent(self.preferences.scale_step_percent);
        crate::preferences::set_title_logo_default(self.preferences.title_logo);
        for project in &mut self.projects {
            project
                .editor
                .adopt_length_unit(self.preferences.length_unit);
        }
        if hidden_active {
            let title = self.registry.workspace(self.mode).tabs[self.tab].title;
            self.tab = self.first_visible_tab(self.mode);
            self.message = crate::localization::localized_format!(
                "{title} hidden · showing {}",
                "{title} ausgeblendet · {} wird angezeigt",
                self.registry.workspace(self.mode).tabs[self.tab].title
            );
            self.message_error = false;
        }
    }
    /// First visible workbench of `mode` usable in the current context.
    pub(super) fn first_visible_tab(&self, mode: Mode) -> usize {
        let editing = self.current().sketch.editing;
        let tabs = &self.registry.workspace(mode).tabs;
        self.preferences
            .visible_tabs(&self.registry, mode)
            .into_iter()
            .find(|i| editing || !tabs[*i].requires_active_sketch)
            .unwrap_or(0)
    }
    /// Ribbon workbenches in display order. A hidden workbench that a tool
    /// routed to stays reachable while it is active (marked `true`).
    pub(super) fn ribbon_tabs(&self) -> Vec<(usize, bool)> {
        let mut tabs: Vec<(usize, bool)> = self
            .preferences
            .visible_tabs(&self.registry, self.mode)
            .into_iter()
            .map(|i| (i, false))
            .collect();
        if !tabs.iter().any(|(i, _)| *i == self.tab) {
            tabs.push((self.tab, true));
        }
        let editing = self.current().sketch.editing;
        let workspace = self.registry.workspace(self.mode);
        tabs.retain(|(i, _)| editing || !workspace.tabs[*i].requires_active_sketch);
        tabs
    }
    pub(super) fn poll_preferences(&mut self) {
        if let Some(result) = self.preference_worker.as_ref().and_then(|w| w.poll()) {
            self.preference_error = result.err();
        }
    }

    pub(super) fn finish_preference_transfer(
        &mut self,
        result: Result<&'static str, String>,
    ) -> Result<(), String> {
        self.file_action = None;
        self.file_document = None;
        self.preference_transfer = Some(result.clone());
        self.message = result?.into();
        self.message_error = false;
        Ok(())
    }

    fn preference_body(
        &self,
        ui: &mut egui::Ui,
        draft: &mut Preferences,
        error: &mut Option<String>,
        transfer: &mut Option<FileAction>,
    ) {
        ui.horizontal_wrapped(|ui| {
            let enabled =
                self.file_action.is_none() && !self.file_busy() && self.file_picker.is_some();
            for (label, action) in [
                ("Export settings", FileAction::ExportPreferences),
                ("Import settings", FileAction::ImportPreferences),
            ] {
                let button = ui.add_enabled(enabled, egui::Button::new(text(label)));
                reveal_focus(ui, &button);
                if button.clicked() {
                    *transfer = Some(action);
                }
            }
        });
        if let Some(result) = &self.preference_transfer {
            match result {
                Ok(label) => {
                    ui.label(text(label));
                }
                Err(problem) => {
                    ui.colored_label(Color32::LIGHT_RED, crate::localization::feedback(problem));
                }
            }
        }
        if let Some(problem) = &self.preference_error {
            ui.colored_label(
                Color32::LIGHT_RED,
                crate::localization::localized_format!(
                    "Preferences: {problem}",
                    "Einstellungen: {problem}"
                ),
            );
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(text("Preferred language"));
            for language in LanguagePreference::ALL {
                let option = ui.radio_value(&mut draft.language, language, language.label());
                reveal_focus(ui, &option);
            }
        });
        ui_scale(ui, draft);
        preference_group(
            ui,
            "Measurement units",
            Some("A length entered as 25 mm or 1 in keeps its explicit unit."),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for unit in LengthUnit::ALL {
                        let option =
                            ui.radio_value(&mut draft.length_unit, unit, text(unit.label()));
                        reveal_focus(ui, &option);
                    }
                });
                ui.label(text(
                    "Length displays and new inputs use this unit. Open fields and saved dimensions keep their units. Parameters, drawing pages and export formats use their own declared units.",
                ));
            },
        );
        preference_group(ui, "Modeling", None, |ui| scale_step(ui, draft));
        preference_group(ui, "Workbenches", None, |ui| {
            workbench_preferences(ui, draft, &self.registry, self.mode, error);
        });
        preference_group(ui, "Drawings", None, |ui| {
            ui.horizontal_wrapped(|ui| {
                let label = "Show app logo in title block on new pages";
                let option = ui.checkbox(&mut draft.title_logo, text(label));
                reveal_focus(ui, &option);
                controls::inspector_help(
                    ui,
                    label,
                    text("Drawing logo"),
                    text("Duplicating a page copies the source page’s title block settings, including the logo."),
                );
            });
            ui.label(text(
                "New drawings and added pages use this default. To change the logo on an existing page, use Page setup.",
            ));
        });
        ui.label(text("Preferences are saved for this user."));
    }

    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut open = true;
        let mut transfer = None;
        let mut draft = self.preferences.clone();
        let mut error = None;
        let max_height = (ctx.content_rect().height() - 24.).max(0.);
        let max_width = (ctx.content_rect().width() - 24.).max(0.);
        let initial_size = egui::vec2(480., 740.).min(egui::vec2(max_width, max_height));
        let window_id = window_layer().id;
        let window = egui::Window::new(text("Settings"))
            .id(window_id)
            .open(&mut open)
            .resizable(true)
            .min_width(290_f32.min(max_width))
            .default_size(initial_size)
            .max_width(max_width)
            .max_height(max_height);
        let window = if self.settings_centering {
            let size = ctx
                .memory(|memory| memory.area_rect(window_id))
                .map_or(initial_size, |area| {
                    area.size().min(egui::vec2(max_width, max_height))
                });
            window
                .current_pos(ctx.content_rect().center() - size / 2.)
                .drag_area(egui::WindowDrag::Off)
        } else {
            window
        };
        window.show(ctx, |ui| {
            controls::inspector_layout(ui);
            ui.spacing_mut().item_spacing.y = 9.;
            let restore_description = text("Restore language, UI scale, measurement units, scale step, workbench visibility and order, and the logo default for new pages.");
            let restore_height = ui.painter().layout(
                restore_description.into(),
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
                controls::inspector_width(ui),
            ).size().y;
            let content_height = ui.available_height().min(max_height - 40.);
            let restore_button_height = 28.;
            let footer_height = restore_height + restore_button_height + 6. + 4. * ui.spacing().item_spacing.y;
            egui::ScrollArea::vertical()
                .id_salt("settings-content")
                .max_height((content_height - footer_height).max(35.))
                .auto_shrink([false, true])
                .show(ui, |ui| self.preference_body(ui, &mut draft, &mut error, &mut transfer));

            ui.add_space(5.);
            ui.separator();
            ui.label(restore_description);
            if ui.add(egui::Button::new(text("Restore defaults")).min_size(egui::vec2(0., restore_button_height))).clicked() {
                draft = Preferences::defaults(&self.registry);
            }
        });
        if self.settings_centering {
            self.settings_centering = open
                && ctx
                    .memory(|memory| memory.area_rect(window_id))
                    .is_some_and(|area| area.center().distance(ctx.content_rect().center()) > 1.);
            if self.settings_centering {
                // The first pass can still use the size cached before the host was resized.
                ctx.request_discard("Center Settings using its measured size");
                ctx.request_repaint();
            }
        }
        if let Some(error) = error {
            self.message = error;
            self.message_error = true;
        }
        if self.preferences.language != draft.language
            || self.preferences.ui_scale_percent != draft.ui_scale_percent
        {
            ctx.request_repaint();
        }
        self.apply_preferences(draft);
        if let Some(action) = transfer {
            self.preference_transfer = None;
            self.file_action = Some(action);
            self.file_document = None;
            self.file_path.clear();
            self.picker_started = false;
            ctx.request_repaint();
        }
        self.settings_open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    struct Storage;
    impl DocumentStorage for Storage {
        fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
            Ok(())
        }
        fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
            Err("unused".into())
        }
    }
    /// Shared in-memory stand-in for the user-local preference file.
    #[derive(Clone, Default)]
    struct Memory(Arc<Mutex<Option<Preferences>>>);
    impl PreferenceStore for Memory {
        fn load(&mut self) -> Result<Option<Preferences>, String> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn save(&mut self, preferences: &Preferences) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(preferences.clone());
            Ok(())
        }
    }
    struct Backend;
    impl crate::viewport::SceneBackend for Backend {
        fn request(&mut self, _: &Document, _: crate::viewport::SceneStamp) -> Result<(), String> {
            Ok(())
        }
        fn poll(&mut self) -> Option<crate::viewport::SceneReply> {
            None
        }
    }
    fn app(store: &Memory) -> Application {
        let mut app = Application::new(Box::new(Storage)).unwrap();
        app.pending_files.clear();
        app.set_model_backends(std::sync::Arc::new(|| Box::new(Backend)));
        app.set_preference_store(Box::new(store.clone()));
        app
    }
    fn wait_saved(app: &mut Application) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(result) = app.preference_worker.as_ref().unwrap().poll() {
                result.unwrap();
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "preference write timed out"
            );
            std::thread::yield_now();
        }
    }
    fn tab(app: &Application, mode: Mode, title: &str) -> usize {
        app.registry
            .workspace(mode)
            .tabs
            .iter()
            .position(|t| t.title == title)
            .unwrap()
    }
    fn titles(app: &Application) -> Vec<&'static str> {
        app.ribbon_tabs()
            .into_iter()
            .map(|(i, _)| app.registry.workspace(app.mode).tabs[i].title)
            .collect()
    }
    #[test]
    fn preferences_persist_across_restart_and_restore_to_defaults() {
        let store = Memory::default();
        let mut first = app(&store);
        let defaults = first.preferences().clone();
        let mut changed = defaults.clone();
        changed.length_unit = LengthUnit::Inch;
        changed.scale_step_percent = 25;
        changed.title_logo = false;
        changed.set_visible(Mode::Model, "Metal", false).unwrap();
        changed
            .set_visible(Mode::Model, "Mechanical", false)
            .unwrap();
        changed
            .move_workbench(Mode::Model, "Mechanical", -1)
            .unwrap();
        let wood = changed.workbenches[&Mode::Model]
            .iter()
            .position(|entry| entry.title == "Wood")
            .unwrap();
        changed
            .move_workbench(Mode::Model, "Wood", -(wood as isize))
            .unwrap();
        first.apply_preferences(changed.clone());
        wait_saved(&mut first);
        drop(first);
        // A restarted application reads the same preferences back.
        let mut second = app(&store);
        assert_eq!(second.preferences(), &changed);
        assert_eq!(crate::preferences::length_unit(), LengthUnit::Inch);
        assert_eq!(crate::preferences::scale_step(), 0.25);
        assert!(!crate::preferences::title_logo_default());
        second.mode = Mode::Model;
        let model = titles(&second);
        assert_eq!(model[0], "Wood");
        assert!(!model.contains(&"Metal"));
        assert!(!model.contains(&"Mechanical"));
        // Restore defaults is persisted the same way.
        second.apply_preferences(Preferences::defaults(&second.registry));
        wait_saved(&mut second);
        assert_eq!(store.0.lock().unwrap().as_ref(), Some(&defaults));
        assert_eq!(crate::preferences::length_unit(), LengthUnit::Millimeter);
        assert_eq!(crate::preferences::scale_step(), 0.1);
        assert!(crate::preferences::title_logo_default());
        // The preference file is independent of the project document.
        assert_eq!(second.current().session.revision(), 0);
    }
    #[test]
    fn language_changes_take_effect_and_survive_an_immediate_restart() {
        let store = Memory::default();
        let mut first = app(&store);
        first.set_system_language(Language::German);
        assert_eq!(first.language(), Language::German);
        let before = first.current().session.document().clone();
        let mut preferences = first.preferences().clone();
        preferences.language = LanguagePreference::English;
        first.apply_preferences(preferences);
        assert_eq!(first.language(), Language::English);
        assert_eq!(first.current().session.document(), &before);
        drop(first);

        let mut restarted = app(&store);
        restarted.set_system_language(Language::German);
        assert_eq!(restarted.language(), Language::English);
        let mut preferences = restarted.preferences().clone();
        preferences.language = LanguagePreference::System;
        restarted.apply_preferences(preferences);
        assert_eq!(restarted.language(), Language::German);
    }
    #[test]
    fn hiding_the_active_workbench_moves_to_a_visible_one_and_showing_restores_it() {
        let store = Memory::default();
        let mut app = app(&store);
        app.mode = Mode::Model;
        let wood = tab(&app, Mode::Model, "Wood");
        app.tab = wood;
        let mut hidden = app.preferences().clone();
        hidden.move_workbench(Mode::Model, "Common", 3).unwrap();
        hidden
            .set_visible(Mode::Model, "Architecture", false)
            .unwrap();
        hidden.set_visible(Mode::Model, "Wood", false).unwrap();
        app.apply_preferences(hidden);
        // The first visible workbench in the chosen order, not a hidden one.
        assert_eq!(app.tab, tab(&app, Mode::Model, "Metal"));
        assert!(app.message.contains("Wood hidden"), "{}", app.message);
        assert!(!titles(&app).contains(&"Wood"));
        // Routing a Wood tool through command entry still works and shows
        // the hidden workbench while it is active.
        for id in [
            "panel",
            "batten",
            "drill",
            "pocket",
            "wood-joint",
            "domino",
            "wood-screw-pilot",
        ] {
            let command = app.registry.tool(id).unwrap().action;
            app.invoke(command, &[], Channel::CommandLine).unwrap();
            assert_eq!(app.tab, wood, "{id}");
            assert!(app.ribbon_tabs().contains(&(wood, true)), "{id}");
            app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        }
        // Showing it again restores it in the chosen position.
        let mut shown = app.preferences().clone();
        shown.set_visible(Mode::Model, "Wood", true).unwrap();
        app.apply_preferences(shown);
        assert!(app.ribbon_tabs().contains(&(wood, false)));
        assert_eq!(app.current().session.revision(), 0);
    }
    #[test]
    fn invalid_stored_preferences_keep_defaults_and_report_the_problem() {
        let store = Memory::default();
        let mut bad = Preferences::defaults(&Registry::default());
        bad.workbenches.get_mut(&Mode::Model).unwrap()[1].title = "\u{7}".into();
        *store.0.lock().unwrap() = Some(bad);
        let app = app(&store);
        assert_eq!(app.preferences(), &Preferences::defaults(&app.registry));
        assert!(app.preference_error.is_some());
    }
    fn transfer(app: &mut Application, kind: crate::file_picker::Kind, path: Option<PathBuf>) {
        use crate::file_picker::{FilePicker, Kind, Reply, Request};
        struct Picker(Kind, Option<PathBuf>, Option<Reply>);
        impl FilePicker for Picker {
            fn start(&mut self, request: Request) -> Result<(), String> {
                assert_eq!(request.kind, self.0);
                if self.0 == Kind::ExportPreferences {
                    assert_eq!(
                        request.suggested_name.as_deref(),
                        Some("ToskCAD-settings.json")
                    );
                }
                self.2 = Some(Reply {
                    id: request.id,
                    result: Ok(self.1.take()),
                });
                Ok(())
            }
            fn poll(&mut self) -> Option<Reply> {
                self.2.take()
            }
        }
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        app.set_file_picker(Box::new(Picker(kind, path, None)));
        app.invoke(Command::Extension("settings"), &[], Channel::Ui)
            .unwrap();
        for _ in 0..3 {
            frame(app, &ctx, vec![]);
        }
        let label = if kind == Kind::ExportPreferences {
            "Export settings"
        } else {
            "Import settings"
        };
        let (at, disabled) = find(&frame(app, &ctx, vec![]), label);
        assert!(!disabled);
        click(app, &ctx, at);
        assert!(app.file_action.is_some());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.file_action.is_some() {
            assert!(std::time::Instant::now() < deadline, "{}", app.message);
            frame(app, &ctx, vec![]);
        }
    }

    #[test]
    fn settings_buttons_transfer_live_preferences_and_restart_without_project_edits() {
        use crate::file_picker::Kind;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("portable settings.json");
        let mut first = app(&Memory::default());
        let mut prefs = first.preferences().clone();
        prefs.length_unit = LengthUnit::Inch;
        prefs.scale_step_percent = 25;
        prefs.title_logo = false;
        prefs.hide_model_start_guide = true;
        prefs.drawing_blueprint = true;
        prefs.set_visible(Mode::Sketch, "Edit", false).unwrap();
        first.apply_preferences(prefs.clone());
        transfer(&mut first, Kind::ExportPreferences, Some(file.clone()));
        assert_eq!(first.preference_transfer, Some(Ok("Settings exported")));
        let profile = Memory::default();
        let mut second = app(&profile);
        let before = second.current().session.document().clone();
        transfer(&mut second, Kind::ImportPreferences, Some(file.clone()));
        assert_eq!(second.preference_transfer, Some(Ok("Settings imported")));
        assert_eq!(second.preferences(), &prefs);
        assert_eq!(crate::preferences::length_unit(), LengthUnit::Inch);
        assert_eq!(second.current().session.document(), &before);
        assert_eq!(second.current().session.revision(), 0);
        drop(second);
        let mut restarted = app(&profile);
        assert_eq!(restarted.preferences(), &prefs);
        std::fs::write(&file, b"invalid").unwrap();
        transfer(&mut restarted, Kind::ImportPreferences, Some(file));
        assert!(matches!(restarted.preference_transfer, Some(Err(_))));
        transfer(&mut restarted, Kind::ImportPreferences, None);
        assert_eq!(restarted.preferences(), &prefs);
        assert_eq!(profile.0.lock().unwrap().as_ref(), Some(&prefs));
    }
    #[test]
    fn settings_command_opens_the_settings_window_from_any_mode() {
        let store = Memory::default();
        let mut app = app(&store);
        for mode in Mode::ALL {
            app.settings_open = false;
            app.mode = mode;
            let settings = app.registry.resolve("settings").unwrap().action;
            assert!(app.enabled(settings));
            app.invoke(settings, &[], Channel::Ui).unwrap();
            assert!(app.settings_open, "{mode:?}");
        }
        assert_eq!(
            app.registry.search("inches")[0].action,
            Command::Extension("settings")
        );
    }
    #[test]
    fn compact_settings_scrolls_to_restore_defaults_after_a_long_diagnostic() {
        let store = Memory::default();
        let mut app = app(&store);
        app.mode = Mode::Model;
        app.settings_open = true;
        app.preference_error = Some(
            "The preferences file could not be read from its configured location. ".repeat(35),
        );
        let original = app.current().session.document().clone();
        let ctx = egui::Context::default();
        crate::theme::configure(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024., 600.));
        let mut frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |_| app.settings_window(&ctx),
            )
        };
        let text = |out: &egui::FullOutput, label: &str| {
            out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    let bounds = egui::Rect::from_min_size(t.pos, t.galley.size());
                    (screen.contains_rect(bounds) && shape.clip_rect.contains_rect(bounds))
                        .then_some(bounds.center())
                }
                _ => None,
            })
        };
        for _ in 0..3 {
            frame(vec![]).drop_without_applying_deltas();
        }
        let out = frame(vec![]);
        let heading = text(&out, "Settings").expect("Settings title");
        out.drop_without_applying_deltas();
        for _ in 0..8 {
            frame(vec![
                egui::Event::PointerMoved(heading + egui::vec2(40., 100.)),
                egui::Event::MouseWheel {
                    phase: egui::TouchPhase::Move,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., -460.),
                    modifiers: Default::default(),
                },
            ])
            .drop_without_applying_deltas();
        }
        let out = frame(vec![]);
        assert!(text(&out, "Show app logo in title block on new pages").is_some());
        assert!(text(&out, "Restore defaults").is_some());
        out.drop_without_applying_deltas();
        assert_eq!(app.current().session.document(), &original);
    }
    /// Labels and bounds of the rendered accessibility tree.
    fn frame(
        app: &mut Application,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Pos2, bool, egui::accesskit::Role)> {
        frame_at_size(app, ctx, egui::vec2(1360., 860.), events)
    }
    fn frame_at_size(
        app: &mut Application,
        ctx: &egui::Context,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Pos2, bool, egui::accesskit::Role)> {
        let output = render_at_size(app, ctx, size, events);
        let nodes = output
            .platform_output
            .accesskit_update
            .as_ref()
            .map(|update| {
                update
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| {
                        let label = node.label().or_else(|| {
                            node.labelled_by().iter().find_map(|label_id| {
                                update.nodes.iter().find_map(|(id, label)| {
                                    (id == label_id).then(|| label.value()).flatten()
                                })
                            })
                        })?;
                        let b = node.bounds()?;
                        Some((
                            label.to_owned(),
                            egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32),
                            node.is_disabled(),
                            node.role(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        output.drop_without_applying_deltas();
        nodes
    }
    fn render_at_size(
        app: &mut Application,
        ctx: &egui::Context,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run_ui(
            egui::RawInput {
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ui| app.show(ui),
        )
    }
    fn click(app: &mut Application, ctx: &egui::Context, at: egui::Pos2) {
        click_at_size(app, ctx, egui::vec2(1360., 860.), at);
    }
    fn click_at_size(app: &mut Application, ctx: &egui::Context, size: egui::Vec2, at: egui::Pos2) {
        for pressed in [true, false] {
            frame_at_size(
                app,
                ctx,
                size,
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }
    fn find(
        nodes: &[(String, egui::Pos2, bool, egui::accesskit::Role)],
        label: &str,
    ) -> (egui::Pos2, bool) {
        nodes
            .iter()
            .filter(|(l, ..)| l == label)
            .max_by_key(|(_, _, _, role)| *role == egui::accesskit::Role::CheckBox)
            .map(|(_, at, disabled, _)| (*at, *disabled))
            .unwrap_or_else(|| panic!("{label} not rendered"))
    }

    #[test]
    fn ui_scale_tracks_native_density_survives_restart_and_resets_by_pointer() {
        let store = Memory::default();
        let make_context = || {
            let ctx = egui::Context::default();
            crate::theme::configure(&ctx);
            ctx
        };
        let draw = |app: &mut Application, ctx: &egui::Context, density: f32, events| {
            let mut input = egui::RawInput {
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1360., 860.) / ctx.zoom_factor(),
                )),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(density);
            ctx.run_ui(input, |ui| app.show(ui))
        };
        let shortcut = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        let mut first = app(&store);
        first.mode = Mode::Model;
        let ctx = make_context();
        let camera = first.current().sketch.camera;
        let document = first.current().session.document().clone();
        for _ in 0..5 {
            draw(&mut first, &ctx, 2., vec![shortcut(egui::Key::Minus)])
                .drop_without_applying_deltas();
        }
        let scaled = draw(&mut first, &ctx, 2., vec![]);
        assert_eq!(scaled.pixels_per_point, 1.5);
        scaled.drop_without_applying_deltas();
        assert_eq!(first.preferences().ui_scale_percent, 75);
        assert_eq!(first.current().sketch.camera, camera);
        assert_eq!(first.current().session.document(), &document);
        drop(first);

        let mut second = app(&store);
        let ctx = make_context();
        second
            .invoke(Command::Extension("settings"), &[], Channel::Ui)
            .unwrap();
        for _ in 0..4 {
            draw(&mut second, &ctx, 2., vec![]).drop_without_applying_deltas();
        }
        let out = draw(&mut second, &ctx, 2., vec![]);
        assert_eq!(out.pixels_per_point, 1.5);
        let center = |label: &str| {
            out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t)
                    if t.galley.text() == label
                        && s.clip_rect.contains_rect(t.visual_bounding_rect()) =>
                {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
        };
        assert!(center("UI scale").is_some() && center("75%").is_some());
        let pos = center("Reset to 100%").unwrap();
        out.drop_without_applying_deltas();
        for pressed in [true, false] {
            draw(
                &mut second,
                &ctx,
                2.,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
        assert_eq!(second.preferences().ui_scale_percent, 100);
        for _ in 0..2 {
            draw(&mut second, &ctx, 2., vec![]).drop_without_applying_deltas();
        }
        assert_eq!(ctx.pixels_per_point(), 2.);
        draw(&mut second, &ctx, 1., vec![shortcut(egui::Key::Equals)])
            .drop_without_applying_deltas();
        let enlarged = draw(&mut second, &ctx, 1., vec![]);
        assert_eq!(enlarged.pixels_per_point, 1.05);
        enlarged.drop_without_applying_deltas();
        draw(&mut second, &ctx, 1., vec![shortcut(egui::Key::Num0)]).drop_without_applying_deltas();
        assert_eq!(second.preferences().ui_scale_percent, 100);
    }

    #[test]
    fn preferences_keep_units_help_and_restore_reachable_at_both_sizes() {
        let title = egui::Id::new("application-settings");
        let restore_copy = "Restore language, UI scale, measurement units, scale step, workbench visibility and order, and the logo default for new pages.";
        let logo_scope = "New drawings and added pages use this default. To change the logo on an existing page, use Page setup.";
        let scale_help = "Choose a step from 1% to 100%. The default is 10%. With a 10% step, a factor of 1.0 can step to 0.9 or 1.1.";
        let logo_help =
            "Duplicating a page copies the source page’s title block settings, including the logo.";
        let painted = |out: &egui::FullOutput, label: &str| {
            out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    let rect = text.visual_bounding_rect();
                    shape.clip_rect.contains_rect(rect).then_some(rect)
                }
                _ => None,
            })
        };
        for size in [egui::vec2(1360., 860.), egui::vec2(1024., 600.)] {
            let store = Memory::default();
            let mut app = app(&store);
            let defaults = app.preferences().clone();
            let document = app.current().session.document().clone();
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            crate::theme::configure(&ctx);
            app.mode = Mode::Model;
            app.invoke(Command::Extension("settings"), &[], Channel::Ui)
                .unwrap();
            for _ in 0..3 {
                frame_at_size(&mut app, &ctx, size, vec![]);
            }
            let window = ctx.memory(|memory| memory.area_rect(title)).unwrap();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            assert!(screen.contains_rect(window));
            let key = |key, modifiers, pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            let mut out = render_at_size(&mut app, &ctx, size, vec![]);
            out.textures_delta.clear();
            let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
            assert!(
                nodes
                    .iter()
                    .any(|(_, node)| node.role() == egui::accesskit::Role::SpinButton
                        && node.description() == Some("Percentage step"))
            );
            assert!(
                nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some("Scale step help")
                        && node.description() == Some(scale_help))
            );
            let spin = painted(&out, "10").unwrap().center();
            let percent = painted(&out, "%").unwrap().center();
            assert!(
                percent.x > spin.x && (percent.y - spin.y).abs() <= 5.,
                "percent {percent:?}, value {spin:?}"
            );
            assert!(painted(&out, "Scale step").unwrap().bottom() < spin.y);
            let footer = painted(&out, restore_copy).unwrap();
            let restore = painted(&out, "Restore defaults").unwrap();
            assert!(footer.bottom() < restore.top());
            assert!(window.contains_rect(footer.union(restore)));
            assert!(painted(&out, scale_help).is_none());
            out.drop_without_applying_deltas();

            click_at_size(&mut app, &ctx, size, spin);
            let mut out = render_at_size(&mut app, &ctx, size, vec![]);
            out.textures_delta.clear();
            assert!(ctx.text_edit_focused());
            assert!(painted(&out, "%").unwrap().center().distance(percent) <= 1.);
            out.drop_without_applying_deltas();
            frame_at_size(
                &mut app,
                &ctx,
                size,
                vec![
                    key(egui::Key::A, egui::Modifiers::COMMAND, true),
                    egui::Event::Text("25".into()),
                    key(egui::Key::Enter, egui::Modifiers::NONE, true),
                ],
            );
            assert_eq!(app.preferences().scale_step_percent, 25);

            click_at_size(&mut app, &ctx, size, spin);
            for pressed in [true, false] {
                frame_at_size(
                    &mut app,
                    &ctx,
                    size,
                    vec![key(egui::Key::Tab, egui::Modifiers::SHIFT, pressed)],
                );
            }
            let mut out = render_at_size(&mut app, &ctx, size, vec![]);
            out.textures_delta.clear();
            assert!(controls::inspector_help_focused(&ctx));
            assert!(painted(&out, scale_help).is_some());
            out.drop_without_applying_deltas();
            frame_at_size(
                &mut app,
                &ctx,
                size,
                vec![key(egui::Key::Escape, egui::Modifiers::NONE, true)],
            );
            assert!(app.settings_open);
            let mut out = render_at_size(&mut app, &ctx, size, vec![]);
            out.textures_delta.clear();
            assert!(painted(&out, scale_help).is_none());
            out.drop_without_applying_deltas();

            for _ in 0..12 {
                frame_at_size(
                    &mut app,
                    &ctx,
                    size,
                    vec![
                        egui::Event::PointerMoved(egui::pos2(
                            window.left() + 38.,
                            window.top() + 100.,
                        )),
                        egui::Event::MouseWheel {
                            phase: egui::TouchPhase::Move,
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0., -330.),
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
            let mut out = render_at_size(&mut app, &ctx, size, vec![]);
            out.textures_delta.clear();
            assert!(painted(&out, "Drawings").is_some());
            assert!(painted(&out, logo_scope).is_some());
            assert!(painted(&out, restore_copy).is_some());
            assert!(
                out.platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some("Drawing logo help")
                        && node.description() == Some(logo_help))
            );
            out.drop_without_applying_deltas();
            let nodes = frame_at_size(&mut app, &ctx, size, vec![]);
            let logo = find(&nodes, "Show app logo in title block on new pages").0;
            let help = find(&nodes, "Drawing logo help").0;
            assert!(window.contains(logo) && window.contains(help));
            click_at_size(&mut app, &ctx, size, logo);
            assert!(!app.preferences().title_logo);
            for _ in 0..3 {
                frame_at_size(&mut app, &ctx, size, vec![egui::Event::PointerMoved(help)]);
            }
            let mut out =
                render_at_size(&mut app, &ctx, size, vec![egui::Event::PointerMoved(help)]);
            out.textures_delta.clear();
            assert!(painted(&out, logo_help).is_some());
            out.drop_without_applying_deltas();

            let nodes = frame_at_size(&mut app, &ctx, size, vec![]);
            click_at_size(&mut app, &ctx, size, find(&nodes, "Restore defaults").0);
            assert_eq!(app.preferences(), &defaults);
            assert_eq!(app.current().session.document(), &document);
            assert_eq!(app.current().session.revision(), 0);
            assert!(!app.current().session.can_undo());
            drop(app);
            assert_eq!(store.0.lock().unwrap().as_ref(), Some(&defaults));
        }
    }
    #[test]
    fn toolbar_settings_recenters_when_reopened_after_resize() {
        let store = Memory::default();
        let mut app = app(&store);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let window_rect = || {
            ctx.memory(|memory| memory.area_rect(egui::Id::new("application-settings")))
                .unwrap()
        };

        for size in [egui::vec2(1360., 860.), egui::vec2(1024., 600.)] {
            frame_at_size(&mut app, &ctx, size, vec![]);
            let nodes = frame_at_size(&mut app, &ctx, size, vec![]);
            click_at_size(&mut app, &ctx, size, find(&nodes, "Settings").0);
            frame_at_size(&mut app, &ctx, size, vec![]);
            let menu = frame_at_size(&mut app, &ctx, size, vec![]);
            click_at_size(&mut app, &ctx, size, find(&menu, "Preferences…").0);
            let nodes = frame_at_size(&mut app, &ctx, size, vec![]);
            assert!(app.settings_open);
            let window = window_rect();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            assert!(
                window.center().distance(screen.center()) <= 1.,
                "{window:?} in {screen:?}"
            );
            assert!(screen.contains_rect(window));
            assert!(window.contains(find(&nodes, "English").0));

            if size.x > 1024. {
                let title = egui::pos2(window.center().x, window.top() + 15.);
                let button = |pos, pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                frame_at_size(
                    &mut app,
                    &ctx,
                    size,
                    vec![egui::Event::PointerMoved(title), button(title, true)],
                );
                for distance in [45., 100.] {
                    frame_at_size(
                        &mut app,
                        &ctx,
                        size,
                        vec![egui::Event::PointerMoved(title - egui::vec2(distance, 0.))],
                    );
                }
                let end = title - egui::vec2(100., 0.);
                frame_at_size(&mut app, &ctx, size, vec![button(end, false)]);
                assert!(window_rect().center().x < screen.center().x - 30.);
            }
            frame_at_size(
                &mut app,
                &ctx,
                size,
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert!(!app.settings_open);
        }
    }
    #[test]
    fn rendered_settings_offer_labeled_unit_and_workbench_controls() {
        let store = Memory::default();
        let mut app = app(&store);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        app.mode = Mode::Model;
        // Preferences and workspace controls share the Settings menu.
        frame(&mut app, &ctx, vec![]);
        let nodes = frame(&mut app, &ctx, vec![]);
        let (gear, _) = find(&nodes, "Settings");
        click(&mut app, &ctx, gear);
        frame(&mut app, &ctx, vec![]);
        let menu = frame(&mut app, &ctx, vec![]);
        for label in [
            "Keyboard Shortcuts",
            "MCP History",
            "Model Tree",
            "Inspector",
        ] {
            find(&menu, label);
        }
        let (preferences, _) = find(&menu, "Preferences…");
        click(&mut app, &ctx, preferences);
        assert!(app.settings_open);
        frame(&mut app, &ctx, vec![]);
        let nodes = frame(&mut app, &ctx, vec![]);
        for label in [
            "Millimeters (mm)",
            "Inches (in)",
            "Wood",
            "Move Wood earlier in Model",
            "Move Wood later in Model",
            "Restore defaults",
        ] {
            find(&nodes, label);
        }
        assert!(nodes.iter().any(|(label, _, disabled, role)| {
            label == "Scale step" && !disabled && *role == egui::accesskit::Role::SpinButton
        }));
        // Common cannot be hidden and cannot move earlier than first.
        // (The ribbon also has an enabled Common tab; the Settings checkbox is disabled.)
        assert!(
            nodes
                .iter()
                .any(|(l, _, disabled, _)| l == "Common" && *disabled)
        );
        assert!(find(&nodes, "Move Common earlier in Model").1);
        let (inches, _) = find(&nodes, "Inches (in)");
        click(&mut app, &ctx, inches);
        assert_eq!(app.preferences().length_unit, LengthUnit::Inch);
        let nodes = frame(&mut app, &ctx, vec![]);
        let (wood, _) = find(&nodes, "Wood");
        click(&mut app, &ctx, wood);
        let nodes = frame(&mut app, &ctx, vec![]);
        let (earlier, _) = find(&nodes, "Move Mechanical earlier in Model");
        click(&mut app, &ctx, earlier);
        app.mode = Mode::Model;
        let ribbon = titles(&app);
        assert!(!ribbon.contains(&"Wood"));
        let mechanical = ribbon.iter().position(|t| *t == "Mechanical").unwrap();
        assert_eq!(ribbon[mechanical + 1], "Metal");
        let nodes = frame(&mut app, &ctx, vec![]);
        let (restore, _) = find(&nodes, "Restore defaults");
        click(&mut app, &ctx, restore);
        assert_eq!(app.preferences(), &Preferences::defaults(&app.registry));
        crate::preferences::set_length_unit(LengthUnit::Millimeter);
    }
    #[test]
    fn switching_units_changes_no_document_value_and_only_blank_rows_adopt_it() {
        let store = Memory::default();
        let mut app = app(&store);
        app.example().unwrap();
        let document = app.current().session.document().clone();
        let revision = app.current().session.revision();
        let values: Vec<_> = app
            .current()
            .session
            .parameters()
            .values
            .values()
            .map(|v| (v.quantity, v.unit))
            .collect();
        let mut inches = app.preferences().clone();
        inches.length_unit = LengthUnit::Inch;
        app.apply_preferences(inches);
        let p = app.current();
        assert_eq!(p.session.document(), &document);
        assert_eq!(p.session.revision(), revision);
        assert!(!p.editor.dirty(), "a unit switch is not a pending edit");
        let after: Vec<_> = p
            .session
            .parameters()
            .values
            .values()
            .map(|v| (v.quantity, v.unit))
            .collect();
        assert_eq!(after, values, "stored units and quantities are unchanged");
        let blank = p.editor.rows.last().unwrap();
        assert!(blank.name.is_empty());
        assert_eq!(blank.unit, "in");
        // Authored rows keep their declared units.
        assert!(
            p.editor.rows[..p.editor.rows.len() - 1]
                .iter()
                .all(|row| row.unit != "in")
        );
        crate::preferences::set_length_unit(LengthUnit::Millimeter);
    }
    #[test]
    fn title_logo_default_seeds_only_new_drawing_pages() {
        use multicad_core::drawings;
        let store = Memory::default();
        let mut app = app(&store);
        let new_page = app.registry.tool("drawing-new").unwrap().action;
        app.invoke(Command::Mode(Mode::Drawings), &[], Channel::Ui)
            .unwrap();
        app.invoke(new_page, &[], Channel::Ui).unwrap();
        let mut hidden = app.preferences().clone();
        hidden.title_logo = false;
        app.apply_preferences(hidden);
        let add_page = app.registry.tool("sheet-page").unwrap().action;
        app.invoke(add_page, &[], Channel::Ui).unwrap();
        let document = app.current().session.document();
        let book = drawings::books(document).next().unwrap();
        let pages: Vec<bool> = drawings::read(document, book)
            .unwrap()
            .pages
            .iter()
            .map(|page| page.settings.app_logo)
            .collect();
        // The existing page keeps its logo; the new page follows Settings.
        assert_eq!(pages, [true, false]);
        crate::preferences::set_title_logo_default(true);
    }
}

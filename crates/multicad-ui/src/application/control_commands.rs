//! Local keyboard access to the current native controls. Capture only on demand.
//! Never send an operating-system event or reuse a previous tool's widget IDs.
use super::*;
use egui::accesskit::{Action, ActionData, ActionRequest, Node, NodeId, Role, TreeId};
use std::collections::HashMap;

struct Control {
    id: NodeId,
    name: String,
    kind: &'static str,
    value: String,
    position: (i32, i32),
}

fn controls(nodes: &[(NodeId, Node)]) -> Vec<Control> {
    let labels: HashMap<_, _> = nodes
        .iter()
        .filter_map(|(id, node)| node.label().or(node.value()).map(|text| (*id, text)))
        .collect();
    let mut rows: Vec<_> = nodes
        .iter()
        .filter_map(|(id, node)| {
            if node.is_disabled() || node.is_hidden() || node.is_read_only() {
                return None;
            }
            let kind = if matches!(
                node.role(),
                Role::TextInput | Role::MultilineTextInput | Role::SearchInput
            ) && node.supports_action(Action::Focus)
            {
                "text"
            } else if node.supports_action(Action::SetValue) && node.numeric_value().is_some() {
                "number"
            } else if node.role() == Role::ComboBox && node.supports_action(Action::Click) {
                "choice"
            } else if node.role() != Role::Label && node.supports_action(Action::Click) {
                "action"
            } else {
                return None;
            };
            let name = node
                .label()
                .or_else(|| {
                    node.labelled_by()
                        .iter()
                        .find_map(|other| labels.get(other).copied())
                })
                .or_else(|| {
                    matches!(kind, "action" | "choice")
                        .then(|| node.value())
                        .flatten()
                })
                .unwrap_or(if kind == "action" {
                    ""
                } else {
                    "Unlabelled input"
                })
                .trim();
            if name.is_empty() {
                return None;
            }
            let value = match kind {
                "number" => node.numeric_value().unwrap().to_string(),
                "text" | "choice" => node.value().unwrap_or_default().into(),
                _ => node
                    .toggled()
                    .map(|value| format!("{value:?}"))
                    .unwrap_or_default(),
            };
            Some(Control {
                id: *id,
                name: name.into(),
                kind,
                value,
                position: node
                    .bounds()
                    .map(|b| (b.y0.round() as i32, b.x0.round() as i32))
                    .unwrap_or_default(),
            })
        })
        .collect();
    rows.sort_by_key(|row| (row.position, row.id.0));
    rows
}

#[derive(Default)]
struct Capture {
    requested: bool,
    rows: Option<Vec<Control>>,
    focus: Option<NodeId>,
}
impl egui::Plugin for Capture {
    fn debug_name(&self) -> &'static str {
        "ToskCAD command fields"
    }
    fn input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        if let Some(target) = self.focus.take() {
            input.events.push(request(target, Action::Focus, None));
        }
    }
    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        if self.requested
            && let Some(update) = output.platform_output.accesskit_update.as_ref()
        {
            self.rows = Some(controls(&update.nodes));
            self.requested = false;
        }
    }
}

fn request(target_node: NodeId, action: Action, data: Option<ActionData>) -> egui::Event {
    egui::Event::AccessKitActionRequest(ActionRequest {
        action,
        target_node,
        target_tree: TreeId::ROOT,
        data,
    })
}

enum Step {
    Capture,
    Resolve,
    Focus(NodeId, String),
    Release(NodeId),
    CloseChoice,
}

pub(super) struct Pending {
    dialog: Option<egui::LayerId>,
    project: EntityId,
    revision: u64,
    mode: Mode,
    tab: usize,
    tool: Option<(usize, Command)>,
    operation: &'static str,
    query: String,
    step: Step,
    retries: u8,
    restore: bool,
    previous: Option<std::collections::HashSet<NodeId>>,
}

impl Pending {
    fn advance(
        &mut self,
        app: &mut Application,
        ctx: &egui::Context,
    ) -> Result<Option<String>, String> {
        if self.dialog != ctx.memory(|m| m.top_modal_layer()) {
            return Err("Dialog changed. Run controls again.".into());
        }
        if self.project != app.current().local_id
            || self.revision != app.current().session.revision()
            || self.mode != app.mode
            || self.tab != app.tab
            || self.tool != app.active_tool
        {
            return Err("Workspace changed. Run controls again.".into());
        }
        let capture = ctx.plugin_or_default::<Capture>();
        match &self.step {
            Step::Capture => {
                self.restore = ctx
                    .accesskit_node_builder(egui::accesskit_root_id(), |_| ())
                    .is_none();
                ctx.enable_accesskit();
                let mut state = capture.lock();
                state.rows = None;
                state.requested = true;
                self.step = Step::Resolve;
            }
            Step::Resolve => {
                let Some(rows) = capture.lock().rows.take() else {
                    if self.retries >= 4 {
                        return Err("No native control snapshot available".into());
                    }
                    self.retries += 1;
                    return Ok(None);
                };
                if self.operation == "controls" {
                    let query = self.query.to_lowercase();
                    let lines: Vec<_> = rows
                        .iter()
                        .filter(|row| row.name.to_lowercase().contains(&query))
                        .map(|row| {
                            format!(
                                "#{} · {} · {} · {} (x {}, y {})",
                                row.id.0,
                                row.kind,
                                row.name,
                                row.value,
                                row.position.1,
                                row.position.0
                            )
                        })
                        .collect();
                    if lines.is_empty() {
                        return Err("No enabled controls match this filter".into());
                    }
                    app.command_history_open = self.dialog.is_none();
                    return Ok(Some(lines.join("\n")));
                }
                let opening_menu = self.operation == "choose" && self.previous.is_none();
                let (name, value) = if self.operation == "set" || opening_menu {
                    let (name, value) = self
                        .query
                        .split_once('=')
                        .ok_or("Supply a label, an equals sign and a value")?;
                    (name.trim(), Some(value.trim()))
                } else {
                    (self.query.as_str(), None)
                };
                let mut matches = rows.iter().filter(|row| {
                    (if opening_menu {
                        row.kind == "choice"
                    } else if let Some(previous) = &self.previous {
                        row.kind == "action" && !previous.contains(&row.id)
                    } else if value.is_some() {
                        matches!(row.kind, "number" | "text")
                    } else {
                        matches!(row.kind, "action" | "choice")
                    }) && (row.name.eq_ignore_ascii_case(name)
                        || (opening_menu && row.value.eq_ignore_ascii_case(name))
                        || name == format!("#{}", row.id.0))
                });
                let Some(row) = matches.next() else {
                    if let Some(previous) = &self.previous {
                        // A new egui popup has a disabled sizing pass before
                        // its options can be activated. Never click the menu twice.
                        if self.retries < 4 {
                            capture.lock().requested = true;
                            self.retries += 1;
                            return Ok(None);
                        }
                        let choices = rows
                            .iter()
                            .filter(|r| !previous.contains(&r.id) && r.kind == "action")
                            .map(|r| r.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        egui::Popup::close_all(ctx);
                        return Err(format!(
                            "No enabled option '{name}'. Available options: {choices}"
                        ));
                    }
                    return Err(format!(
                        "No enabled {} named '{name}'. Try controls.",
                        if value.is_some() { "input" } else { "action" }
                    ));
                };
                if matches.next().is_some() {
                    return Err(format!(
                        "Ambiguous label '{name}'. Use controls and the #ID."
                    ));
                }
                if opening_menu {
                    let option = value.unwrap();
                    if option.is_empty() {
                        return Err("Specify a menu option".into());
                    }
                    if egui::Popup::is_any_open(ctx) {
                        return Err("Close the open menu before choosing a value".into());
                    }
                    if row.value.eq_ignore_ascii_case(option) {
                        return Ok(Some(format!("Already selected {option}")));
                    }
                    self.retries = 0;
                    self.previous = Some(rows.iter().map(|r| r.id).collect());
                    self.query = option.into();
                    ctx.input_mut(|input| input.events.push(request(row.id, Action::Click, None)));
                    capture.lock().requested = true;
                    return Ok(None);
                }
                let event = match value {
                    None => request(row.id, Action::Click, None),
                    Some(text) if row.kind == "number" => {
                        let number = text
                            .parse::<f64>()
                            .ok()
                            .filter(|v| v.is_finite())
                            .ok_or("Supply a finite number")?;
                        request(
                            row.id,
                            Action::SetValue,
                            Some(ActionData::NumericValue(number)),
                        )
                    }
                    Some(text) => {
                        capture.lock().focus = Some(row.id);
                        self.step = Step::Focus(row.id, text.into());
                        return Ok(None);
                    }
                };
                ctx.input_mut(|input| input.events.push(event));
                if self.previous.is_some() {
                    self.step = Step::CloseChoice;
                    return Ok(None);
                }
                return Ok(Some(format!("Requested {} · {}", self.operation, row.name)));
            }
            Step::CloseChoice => {
                // AccessKit activation has no pointer release to dismiss the popup.
                egui::Popup::close_all(ctx);
                return Ok(Some(format!("Selected {}", self.query)));
            }
            Step::Focus(id, text) => {
                let focused = ctx
                    .memory(|m| m.focused())
                    .is_some_and(|f| f.accesskit_id() == *id);
                if !focused {
                    if self.retries >= 5 {
                        return Err("The requested field could not receive focus".into());
                    }
                    self.retries += 1;
                    return Ok(None);
                }
                if ctx.input(|i| {
                    i.events.iter().any(|e| {
                        matches!(
                            e,
                            egui::Event::Text(_)
                                | egui::Event::Paste(_)
                                | egui::Event::PointerButton { .. }
                        )
                    })
                }) {
                    return Err("Input interrupted by another edit".into());
                }
                let key = |key, modifiers| egui::Event::Key {
                    key,
                    modifiers,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                };
                ctx.input_mut(|input| {
                    input
                        .events
                        .push(key(egui::Key::A, egui::Modifiers::COMMAND));
                    input.events.push(if text.is_empty() {
                        key(egui::Key::Backspace, egui::Modifiers::NONE)
                    } else {
                        egui::Event::Text(text.clone())
                    });
                });
                self.step = Step::Release(*id);
            }
            Step::Release(id) => {
                ctx.memory_mut(|m| {
                    if let Some(focused) = m.focused().filter(|f| f.accesskit_id() == *id) {
                        m.surrender_focus(focused)
                    }
                });
                return Ok(Some("Input sent to native validation".into()));
            }
        }
        Ok(None)
    }
}

impl Application {
    /// Only control commands belong to an application dialog. Keep the
    /// background disabled and never target an OS dialog or a confirmation.
    pub(super) fn dialog_command_line(&mut self, ctx: &egui::Context, open: bool) {
        let Some(layer) = ctx.memory(|m| m.top_modal_layer()) else {
            self.dialog_command = None;
            return;
        };
        let project = self.current();
        if self.close_confirm
            || self.close_project_confirm.is_some()
            || self.parameter_leave.is_some()
            || self.startup_update.modal_visible()
            || self.file_action.is_some()
            || self.replacement.is_some()
            || project.sketch.model_deletion_pending()
            || !(project.sketch.symbol_library_active()
                || self.import_open
                || project.equipment_catalog.is_some()
                || project.planting_catalog
                || project.exchange.panel_cut_list_open()
                || self.render_preview.is_some()
                || self.library_management_open
                || project.exchange.drawing_pdf_open())
        {
            self.dialog_command = None;
            return;
        }
        if open {
            self.dialog_command = Some((layer, String::new()));
        }
        let Some((owner, line)) = &mut self.dialog_command else {
            return;
        };
        if *owner != layer {
            self.dialog_command = None;
            return;
        }
        let mut area = ctx.content_rect().shrink(6.);
        area.min.y = (area.max.y - 94.).max(area.min.y);
        let mut ui = egui::Ui::new(
            ctx.clone(),
            egui::Id::new("dialog-command"),
            egui::UiBuilder::new().layer_id(layer).max_rect(area),
        );
        let submit = egui::Frame::new()
            .fill(Color32::BLACK)
            .inner_margin(5.)
            .show(&mut ui, |ui| {
                let input = ui.add(
                    egui::TextEdit::singleline(line)
                        .desired_width(f32::INFINITY)
                        .hint_text("controls, set, choose, press"),
                );
                if open {
                    input.request_focus();
                }
                egui::ScrollArea::vertical().max_height(45.).show(ui, |ui| {
                    ui.small(&self.message);
                });
                input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
            })
            .inner;
        if submit {
            let input = std::mem::take(line);
            if matches!(
                self.registry.parse_line(&input),
                Ok((
                    Command::Extension("controls" | "set" | "choose" | "press"),
                    _
                ))
            ) {
                self.submit_line(input);
            } else {
                self.message = "This dialog accepts controls, set, choose and press only".into();
                self.message_error = true;
            }
        }
    }

    /// Enumerate exactly what the local controls command can address in this
    /// frame. The offscreen manual runner uses this to verify its field guide.
    pub fn command_fields(output: &egui::FullOutput) -> Vec<(String, &'static str, String)> {
        output
            .platform_output
            .accesskit_update
            .as_ref()
            .map(|tree| {
                controls(&tree.nodes)
                    .into_iter()
                    .map(|c| (c.name, c.kind, c.value))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn queue_control(
        &mut self,
        operation: &'static str,
        args: &[&str],
        channel: Channel,
    ) -> Result<(), String> {
        if channel != Channel::CommandLine {
            return Err("Control commands are local to the command line".into());
        }
        if self.control_command.is_some() {
            return Err("Wait for the current field change".into());
        }
        if operation != "controls" && args.is_empty() {
            return Err(format!("Type help {operation} for syntax"));
        }
        self.control_command = Some(Pending {
            dialog: self.dialog_command.as_ref().map(|(layer, _)| *layer),
            project: self.current().local_id,
            revision: self.current().session.revision(),
            mode: self.mode,
            tab: self.tab,
            tool: self.active_tool,
            operation,
            query: args.join(" "),
            step: Step::Capture,
            retries: 0,
            restore: false,
            previous: None,
        });
        self.message = "Reading current controls…".into();
        Ok(())
    }

    pub(super) fn run_control_command(&mut self, ctx: &egui::Context) {
        let Some(mut pending) = self.control_command.take() else {
            return;
        };
        ctx.request_repaint();
        let result = match pending.advance(self, ctx) {
            Ok(None) => {
                self.control_command = Some(pending);
                return;
            }
            Ok(Some(message)) => Ok(message),
            Err(error) => Err(error),
        };
        if pending.restore {
            ctx.disable_accesskit();
        }
        if let Some(capture) = ctx.plugin_opt::<Capture>() {
            *capture.lock() = Capture::default();
        }
        let error = result.is_err();
        let message = result.unwrap_or_else(|e| e);
        if let Some(record) =
            self.command_log.iter_mut().rev().find(|r| {
                r.channel == Channel::CommandLine && r.result == "Reading current controls…"
            })
        {
            record.error = error;
            record.result = message.clone();
        }
        if pending.project == self.current().local_id {
            self.message_error = error;
            self.message = message;
        }
    }
}

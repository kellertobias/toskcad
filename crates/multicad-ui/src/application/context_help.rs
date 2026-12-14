//! Context help intercepts the press before egui dispatches any action.
//! Only the selected control's accessible name and description are kept.
use super::Application;
use crate::{controls, icons, localization::text};
use eframe::egui;
use egui::{
    Context, Event, Pos2,
    accesskit::{Node, NodeId, Role},
};

mod manual;

#[derive(Clone)]
struct Topic {
    title: String,
    description: String,
    role: Role,
}

#[derive(Default)]
struct Picker {
    armed: bool,
    position: Option<Pos2>,
    swallow_release: Option<egui::PointerButton>,
    topic: Option<Topic>,
    command: Option<&'static str>,
    had_accesskit: bool,
    restore: bool,
}
impl egui::Plugin for Picker {
    fn debug_name(&self) -> &'static str {
        "ToskCAD help"
    }
    fn input_hook(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        if !self.armed && self.swallow_release.is_none() && self.topic.is_none() {
            return;
        }
        input.events.retain(|event| match *event {
            Event::Key {
                key: egui::Key::Escape,
                pressed: true,
                ..
            } if self.armed || self.topic.is_some() => {
                self.armed = false;
                self.position = None;
                self.topic = None;
                egui::Popup::close_all(ctx);
                ctx.request_repaint();
                false
            }
            Event::PointerButton {
                pos,
                button,
                pressed: true,
                ..
            } if self.armed => {
                self.swallow_release = Some(button);
                if button == egui::PointerButton::Primary {
                    self.position = Some(pos);
                    self.command = None;
                    if !self.had_accesskit {
                        ctx.enable_accesskit();
                        self.restore = true;
                    }
                } else {
                    self.armed = false;
                }
                false
            }
            Event::PointerButton {
                button,
                pressed: false,
                ..
            } if self.swallow_release == Some(button) => {
                self.swallow_release = None;
                false
            }
            Event::Touch { .. } if self.armed || self.swallow_release.is_some() => false,
            _ => true,
        });
        if let Some(pos) = self.position {
            input.events.push(Event::PointerMoved(pos));
        }
    }
    fn output_hook(&mut self, ctx: &Context, out: &mut egui::FullOutput) {
        let tree = out.platform_output.accesskit_update.as_ref();
        if let Some(pos) = self.position.take() {
            let topic = tree.and_then(|tree| hit(ctx, &tree.nodes, pos));
            self.topic = Some(topic.unwrap_or_else(|| Topic {
                title: text("Viewport").into(),
                description: String::new(),
                role: Role::Pane,
            }));
            self.armed = false;
            egui::Popup::close_all(ctx);
            ctx.request_repaint();
        }
        if self.restore {
            ctx.disable_accesskit();
            self.restore = false;
        } else {
            self.had_accesskit = tree.is_some();
        }
        if self.armed {
            out.platform_output.cursor_icon = egui::CursorIcon::Help;
        }
    }
}

fn caption(node: &Node) -> Option<&str> {
    node.label().or_else(|| {
        if node.role() == Role::Label {
            node.value()
        } else {
            None
        }
    })
}
fn hit(ctx: &Context, nodes: &[(NodeId, Node)], pos: Pos2) -> Option<Topic> {
    let hovered = ctx.interaction_snapshot(|snapshot| {
        snapshot
            .hovered
            .iter()
            .map(|id| id.accesskit_id())
            .collect::<Vec<_>>()
    });
    let (_, node, name) = nodes
        .iter()
        .filter_map(|(id, node)| {
            let b = node.bounds()?;
            let rect = egui::Rect::from_min_max(
                egui::pos2(b.x0 as f32, b.y0 as f32),
                egui::pos2(b.x1 as f32, b.y1 as f32),
            );
            if !rect.contains(pos)
                || matches!(
                    node.role(),
                    Role::GenericContainer | Role::Window | Role::Pane
                )
            {
                return None;
            }
            let name = node
                .labelled_by()
                .iter()
                .find_map(|other| {
                    nodes
                        .iter()
                        .find(|(k, _)| k == other)
                        .and_then(|(_, n)| caption(n))
                })
                .or_else(|| caption(node))?;
            let rank = (
                !hovered.contains(id),
                node.role() == Role::Label,
                rect.area() as u32,
            );
            Some((rank, node, name))
        })
        .min_by_key(|(rank, _, _)| *rank)?;
    Some(Topic {
        title: name.split(" · ").next().unwrap_or(name).trim().to_owned(),
        description: node.description().unwrap_or_default().into(),
        role: node.role(),
    })
}

// A shared label such as Box can refer to different tools in one workspace.
pub(crate) fn tool(response: &egui::Response, id: &'static str) {
    if response.contains_pointer()
        && let Some(plugin) = response.ctx.plugin_opt::<Picker>()
    {
        let mut picker = plugin.lock();
        if picker.position.is_some() {
            picker.command = Some(id);
        }
    }
}

// A launcher only reveals more choices. Keep help armed until the user
// selects a leaf so no menu command has to run to discover its name.
pub(crate) fn menu(response: &egui::Response) {
    let ctx = &response.ctx;
    if response.contains_pointer()
        && let Some(plugin) = ctx.plugin_opt::<Picker>()
    {
        let mut picker = plugin.lock();
        if picker.position.take().is_some() {
            egui::Popup::open_id(ctx, egui::Popup::default_response_id(response));
        }
    }
}

pub(super) fn button(ui: &mut egui::Ui) {
    let plugin = ui.ctx().plugin_or_default::<Picker>();
    let armed = plugin.lock().armed;
    let r = icons::compact_button(ui, icons::Icon::Help, text("Help"));
    if armed {
        ui.painter().rect_stroke(
            r.rect,
            4.,
            egui::Stroke::new(1.5, egui::Color32::LIGHT_BLUE),
            egui::StrokeKind::Inside,
        );
    }
    if r.clicked() {
        plugin.lock().armed = true;
        ui.ctx().request_repaint();
    } else if armed && r.contains_pointer() {
        let mut picker = plugin.lock();
        if picker.position.take().is_some() {
            picker.armed = false;
        }
    }
}
pub(super) fn modal_open(ctx: &Context) -> bool {
    ctx.plugin_or_default::<Picker>().lock().topic.is_some()
}
fn field_hint(topic: &Topic) -> &'static str {
    let matches = |label| topic.title == text(label);
    let hint = if matches("Width along U") {
        "Sets the size along the first axis of the sketch plane. Enter a length, check the preview and choose Apply."
    } else if matches("Depth along V") {
        "Sets the size along the second axis of the sketch plane. Enter a length, check the preview and choose Apply."
    } else if matches("Examples…") {
        "Browse the included projects. Choose an example to open a working copy, then use Save Project As to keep your changes."
    } else if matches("Preferences…") {
        "Open the application settings to change your language, units and input preferences."
    } else if matches("Apply") {
        "Commit the preview to the project. If Apply is unavailable, check the required selections and field messages."
    } else if matches("Cancel") {
        "Close the current tool and discard its uncommitted changes."
    } else if matches("Find tools") {
        "Type part of a tool name or command. Use the arrow keys to select a result and press Enter to run it."
    } else {
        match topic.role {
            Role::TextInput | Role::MultilineTextInput | Role::NumberInput | Role::SpinButton => {
                "Click the field to edit this setting. Replace the value, then press Tab to check it before continuing."
            }
            Role::Slider => {
                "Drag the handle to adjust the value. Use the arrow keys for smaller steps."
            }
            Role::CheckBox => {
                "Click the box to turn this option on or off. A tick means it is enabled."
            }
            Role::RadioButton => "Choose this option to replace the current choice in this group.",
            Role::ComboBox => "Open the list and choose a value for this setting.",
            Role::Pane => {
                "Click an object to select it. Scroll to zoom and use the view controls to change direction."
            }
            _ => {
                "Choose this control in the current workspace. If it is unavailable, check the selection and finish any active edit first."
            }
        }
    };
    text(hint)
}

pub(super) fn show(app: &Application, ctx: &Context) {
    let plugin = ctx.plugin_or_default::<Picker>();
    let (armed, topic, command) = {
        let p = plugin.lock();
        (p.armed, p.topic.clone(), p.command)
    };
    if armed {
        let at = ctx.content_rect().center_top() + egui::vec2(0., 42.);
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::new("pick-help-hint"),
        ));
        let galley = painter.layout_no_wrap(
            text("Choose a control for help · Esc to cancel").into(),
            egui::FontId::proportional(13.),
            egui::Color32::WHITE,
        );
        let rect = egui::Align2::CENTER_TOP.anchor_size(at, galley.size());
        painter.rect_filled(
            rect.expand2(egui::vec2(9., 4.)),
            6.,
            egui::Color32::from_rgb(28, 78, 124),
        );
        painter.galley(rect.min, galley, egui::Color32::WHITE);
    }
    let Some(topic) = topic else { return };
    let modal = controls::modal(ctx, "context-help", "Tool help", |ui| {
        ui.strong(&topic.title);
        let tool = command.and_then(|id| app.registry.tool(id)).or_else(|| {
            app.registry
                .tools
                .iter()
                .filter(|t| t.display_label() == topic.title || t.label == topic.title)
                .max_by_key(|t| {
                    app.registry
                        .location(t.action)
                        .is_some_and(|(m, _)| m == app.mode)
                })
        });
        let article = tool
            .and_then(|t| manual::lookup(t.id))
            .or_else(|| manual::lookup(&topic.title));
        egui::ScrollArea::vertical()
            .max_height((ctx.content_rect().height() - 190.).clamp(90., 460.))
            .show(ui, |ui| {
                if let Some(entry) = article {
                    if entry.title != topic.title {
                        ui.label(&entry.title);
                    }
                    ui.weak(&entry.location);
                    ui.add_space(6.);
                    ui.label(&entry.description);
                    for (i, step) in entry.steps.iter().enumerate() {
                        ui.label(format!("{}. {step}", i + 1));
                    }
                    if !entry.command.is_empty() {
                        ui.separator();
                        ui.label(text("Command example"));
                        ui.monospace(&entry.command);
                        if !entry.note.is_empty() {
                            ui.small(&entry.note);
                        }
                    }
                } else {
                    let requirement = tool.map_or("", |t| {
                        crate::tool_artwork::description(t.id).unwrap_or_else(|| t.selection_help())
                    });
                    if !topic.description.is_empty() {
                        ui.label(&topic.description);
                    }
                    if !requirement.is_empty() {
                        ui.label(text(requirement));
                    } else if topic.description.is_empty() {
                        ui.label(field_hint(&topic));
                    }
                    if let Some(tool) = tool {
                        ui.monospace(tool.syntax());
                    }
                }
            });
        ui.separator();
        ui.button(text("Close help")).clicked()
    });
    if modal.inner || modal.should_close() {
        plugin.lock().topic = None;
    }
}

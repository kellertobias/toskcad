//! Local tag tokens stay editable until their explicit inline confirmation.
use crate::egui::{self, Color32, Stroke, Vec2};
use std::collections::BTreeSet;
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Tags {
    pub tokens: Vec<String>,
    pub text: String,
}
impl Tags {
    pub fn from_values(values: BTreeSet<String>) -> Self {
        Self {
            tokens: values.into_iter().collect(),
            text: String::new(),
        }
    }
    pub fn values(&self) -> BTreeSet<String> {
        self.tokens
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(self.text.as_str()))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    }
    fn tokenize(&mut self) -> bool {
        let Some(last) = self.text.rfind([',', '\n', '\r']) else {
            return false;
        };
        let prefix = self.text[..=last].to_owned();
        self.text = self.text[last + 1..].to_owned();
        for value in prefix
            .split([',', '\n', '\r'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !self.tokens.iter().any(|t| t == value) {
                self.tokens.push(value.into());
            }
        }
        true
    }
}
#[derive(Default)]
pub(super) struct Actions {
    pub apply: bool,
    pub discard: bool,
}
pub(super) fn show(
    ui: &mut egui::Ui,
    tags: &mut Tags,
    label: egui::Id,
    editable: bool,
    can_apply: bool,
    can_discard: bool,
) -> Actions {
    let mut actions = Actions::default();
    egui::Frame::new()
        .fill(ui.visuals().text_edit_bg_color())
        .stroke(Stroke::new(1., Color32::from_rgb(78, 98, 122)))
        .corner_radius(5)
        .inner_margin(6)
        .show(ui, |ui| {
            let width = crate::controls::inspector_width(ui);
            ui.set_max_width(width);
            let hint = crate::localization::text("Add a tag…");
            let hint_width = ui
                .painter()
                .layout_no_wrap(
                    hint.into(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    Color32::WHITE,
                )
                .size()
                .x
                .ceil()
                + 4.;
            let actions_width = ACTION_SIZE * 2. + GAP;
            let side_by_side = width >= hint_width + GAP + actions_width + 56.;
            let field_width = if side_by_side {
                width - actions_width - GAP
            } else {
                width
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(GAP);
                let enter = ui
                    .add_enabled_ui(editable, |ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(field_width, 0.),
                            egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                            |ui| edit(ui, tags, label, hint, hint_width.min(field_width)),
                        )
                        .inner
                    })
                    .inner;
                if !side_by_side {
                    ui.end_row();
                }
                actions.apply = action(ui, "Apply tags", can_apply, true) || editable && enter;
                actions.discard = action(ui, "Discard tag edits", can_discard, false);
            });
        });
    actions
}

const GAP: f32 = 4.;
const ACTION_SIZE: f32 = 24.;

fn edit(
    ui: &mut egui::Ui,
    tags: &mut Tags,
    label: egui::Id,
    hint: &str,
    minimum_entry_width: f32,
) -> bool {
    let width = ui.available_width();
    let mut remove = None;
    for (index, tag) in tags.tokens.iter().enumerate() {
        if chip(ui, tag, width) {
            remove = Some(index);
        }
    }
    if let Some(index) = remove {
        tags.tokens.remove(index);
    }
    if ui.available_size_before_wrap().x < minimum_entry_width {
        ui.end_row();
    }
    let field_width = ui.available_size_before_wrap().x;
    let id = ui.id().with("tag-entry");
    let focused = ui.memory(|memory| memory.has_focus(id));
    let response = ui
        .add(
            egui::TextEdit::singleline(&mut tags.text)
                .id(id)
                .hint_text(hint)
                .font(egui::TextStyle::Body)
                .vertical_align(egui::Align::Center)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .desired_width(field_width)
                .min_size(Vec2::new(0., 23.)),
        )
        .labelled_by(label);
    if tags.tokenize() {
        ui.ctx().request_repaint();
    }
    focused
        && response.lost_focus()
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
}

fn chip(ui: &mut egui::Ui, tag: &str, width: f32) -> bool {
    const REMOVE: f32 = 23.;
    const PADDING: f32 = 7.;
    let mut layout = egui::text::LayoutJob::simple(
        tag.into(),
        egui::FontId::proportional(12.),
        Color32::WHITE,
        (width - REMOVE - PADDING).max(0.),
    );
    layout.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(layout);
    let size = Vec2::new(
        (galley.size().x + REMOVE + PADDING).min(width),
        (galley.size().y + 4.).max(23.),
    );
    let (rect, badge) = ui.allocate_exact_size(size, egui::Sense::hover());
    badge.on_hover_text(tag);
    ui.painter()
        .rect_filled(rect, 10, Color32::from_rgb(45, 70, 96));
    let text = egui::Rect::from_min_max(
        rect.min + egui::vec2(PADDING, 0.),
        rect.max - egui::vec2(REMOVE, 0.),
    );
    ui.painter()
        .with_clip_rect(text.intersect(ui.clip_rect()))
        .galley(
            egui::pos2(text.left(), rect.center().y - galley.size().y * 0.5),
            galley,
            Color32::WHITE,
        );
    let close = egui::Rect::from_center_size(
        egui::pos2(rect.right() - REMOVE * 0.5, rect.center().y),
        Vec2::splat(REMOVE),
    );
    let response = ui.interact(
        close,
        ui.id().with(("remove-tag", tag)),
        egui::Sense::click(),
    );
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(close.shrink(2.), 5, ui.visuals().widgets.hovered.bg_fill);
    }
    cross(ui, close.shrink(8.), ui.visuals().text_color());
    let label = crate::localization::localized_format!("Remove tag {tag}", "Tag {tag} entfernen");
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &label)
    });
    response.on_hover_text(label).clicked()
}

fn action(ui: &mut egui::Ui, label: &str, enabled: bool, check: bool) -> bool {
    let label = crate::localization::text(label);
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(Vec2::splat(ACTION_SIZE), egui::Sense::click());
            if response.hovered() || response.has_focus() {
                ui.painter()
                    .rect_filled(rect, 4, Color32::from_rgb(46, 62, 80));
            }
            let color = if !ui.is_enabled() {
                ui.visuals().weak_text_color()
            } else if check {
                Color32::from_rgb(129, 197, 162)
            } else {
                ui.visuals().text_color()
            };
            let r = rect.shrink(7.);
            if check {
                ui.painter().line_segment(
                    [
                        egui::pos2(r.left(), r.center().y),
                        egui::pos2(r.center().x - 1., r.bottom()),
                    ],
                    Stroke::new(1.7, color),
                );
                ui.painter().line_segment(
                    [
                        egui::pos2(r.center().x - 1., r.bottom()),
                        egui::pos2(r.right(), r.top()),
                    ],
                    Stroke::new(1.7, color),
                );
            } else {
                cross(ui, r, color);
            }
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
            });
            response.on_hover_text(label)
        })
        .inner;
    response.clicked()
}
fn cross(ui: &egui::Ui, rect: egui::Rect, color: Color32) {
    ui.painter().line_segment(
        [rect.left_top(), rect.right_bottom()],
        Stroke::new(1.5, color),
    );
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_top()],
        Stroke::new(1.5, color),
    );
}

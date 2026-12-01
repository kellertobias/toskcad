use crate::{egui, preferences};

fn start_text(event: &egui::Event) -> Option<&str> {
    match event {
        egui::Event::Text(text) | egui::Event::Paste(text) => Some(text),
        _ => None,
    }
}

fn starts_numeric(text: &str) -> bool {
    text.trim_start()
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit() || "+-.=".contains(c))
}

pub(crate) fn starts_typing(ctx: &egui::Context) -> bool {
    ctx.input(|input| {
        input.focused
            && input
                .events
                .iter()
                .filter_map(start_text)
                .any(starts_numeric)
    })
}

pub(crate) fn take_start_text(ctx: &egui::Context) -> String {
    ctx.input_mut(|input| {
        let mut typed = String::new();
        input.events.retain(|event| {
            if let Some(text) = start_text(event)
                && (!typed.is_empty() || starts_numeric(text))
            {
                typed.push_str(text);
                return false;
            }
            true
        });
        typed
    })
}

pub(crate) fn parse_pair(
    text: &str,
    mut coordinate: impl FnMut(&str) -> Result<f64, String>,
) -> Result<[f64; 2], String> {
    let (x, y) = text
        .split_once(';')
        .ok_or("Enter both coordinates as X;Y")?;
    if x.trim().is_empty() || y.trim().is_empty() || y.contains(';') {
        return Err("Enter both coordinates as X;Y".into());
    }
    let value = [coordinate(x)?, coordinate(y)?];
    if value.iter().any(|v| !v.is_finite() || v.abs() > 1e9) {
        return Err("Each coordinate must be finite and within ±1,000,000,000 mm".into());
    }
    Ok(value)
}

/// A floating coordinate field for path tools waiting for their first point.
#[derive(Default)]
pub(crate) struct PlanPointEntry {
    text: String,
    error: Option<String>,
}

impl PlanPointEntry {
    pub(crate) fn reset(&mut self, ctx: &egui::Context) {
        *self = Self::default();
        ctx.memory_mut(|memory| memory.surrender_focus(egui::Id::new("plan-first-point-field")));
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, rect: egui::Rect) -> Option<[f64; 2]> {
        let id = egui::Id::new("plan-first-point-field");
        let focused = ctx.memory(|memory| memory.has_focus(id));
        let mut request_focus = false;
        if !focused && !ctx.text_edit_focused() {
            let typed = take_start_text(ctx);
            if !typed.is_empty() {
                self.text = typed;
                request_focus = true;
            }
        }
        let submit = (focused || request_focus)
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        let unit = preferences::length_unit();
        egui::Area::new(egui::Id::new("plan-first-point"))
            .order(egui::Order::Foreground)
            .interactable(focused || request_focus)
            .fixed_pos(rect.left_top() + egui::vec2(12., 44.))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(crate::localization::text("First point"));
                        let input = ui.add(
                            egui::TextEdit::singleline(&mut self.text)
                                .id(id)
                                .lock_focus(true)
                                .desired_width(100.)
                                .hint_text("X;Y"),
                        );
                        if request_focus {
                            input.request_focus();
                        }
                        if input.changed() {
                            self.error = None;
                        }
                        ui.label(unit.symbol());
                    });
                    if let Some(error) = &self.error {
                        ui.colored_label(
                            egui::Color32::LIGHT_RED,
                            crate::localization::feedback(error),
                        );
                    }
                });
            });
        if !submit {
            return None;
        }
        match parse_pair(&self.text, |text| {
            multicad_core::parameters::parse_length(text, unit).map(|value| value.millimeters())
        }) {
            Ok(point) => {
                self.reset(ctx);
                Some(point)
            }
            Err(error) => {
                self.error = Some(error);
                ctx.request_repaint();
                None
            }
        }
    }
}

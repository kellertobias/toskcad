//! Mechanisms are part of the shared opening type. Changing one creates a
//! new type for this opening, leaving other instances of the old type alone.
use super::{DimensionField, OpeningKind, OpeningPanel, TrackDoorStyle};
use crate::{controls, egui, localization};
use multicad_core::{document::Document, model::length};

const MECHANISMS: [Option<TrackDoorStyle>; 8] = [
    None,
    Some(TrackDoorStyle::SlideStart),
    Some(TrackDoorStyle::SlideEnd),
    Some(TrackDoorStyle::BiParting),
    Some(TrackDoorStyle::Bypass),
    Some(TrackDoorStyle::RollerInside),
    Some(TrackDoorStyle::RollerOutside),
    Some(TrackDoorStyle::Sectional),
];

pub(in crate::modeling) fn track_style(kind: &OpeningKind) -> Option<TrackDoorStyle> {
    match kind {
        OpeningKind::TrackDoor { style } => Some(*style),
        _ => None,
    }
}

fn label(style: Option<TrackDoorStyle>) -> &'static str {
    localization::text(match style {
        None => "Hinged door",
        Some(TrackDoorStyle::SlideStart) => "Sliding · toward wall start",
        Some(TrackDoorStyle::SlideEnd) => "Sliding · toward wall end",
        Some(TrackDoorStyle::BiParting) => "Sliding · center opening",
        Some(TrackDoorStyle::Bypass) => "Sliding · bypass",
        Some(TrackDoorStyle::RollerInside) => "Roller shutter · inside",
        Some(TrackDoorStyle::RollerOutside) => "Roller shutter · outside",
        Some(TrackDoorStyle::Sectional) => "Sectional garage door",
    })
}

pub(in crate::modeling) fn type_name(style: Option<TrackDoorStyle>, width: &str) -> String {
    let name = if style.is_some() {
        label(style)
    } else {
        "Door"
    };
    format!("{name} {width}")
}

fn default_size(style: Option<TrackDoorStyle>) -> [f64; 2] {
    match style {
        None => [900., 2100.],
        Some(TrackDoorStyle::SlideStart | TrackDoorStyle::SlideEnd) => [1000., 2100.],
        Some(TrackDoorStyle::BiParting | TrackDoorStyle::Bypass) => [1800., 2100.],
        Some(TrackDoorStyle::RollerInside | TrackDoorStyle::RollerOutside) => [2400., 2200.],
        Some(TrackDoorStyle::Sectional) => [2500., 2250.],
    }
}

pub(in crate::modeling) fn picker(ui: &mut egui::Ui, style: &mut Option<TrackDoorStyle>) -> bool {
    let before = *style;
    let title = localization::text("Door mechanism");
    ui.label(title);
    let response = controls::inspector_combo(ui, "door-mechanism")
        .selected_text(label(*style))
        .show_ui(ui, |ui| {
            for option in MECHANISMS {
                ui.selectable_value(style, option, label(option));
            }
        })
        .response;
    response.widget_info(|| {
        let mut info =
            egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, ui.is_enabled(), title);
        info.current_text_value = Some(label(*style).to_owned());
        info
    });
    if let Some(selected) = style {
        let [width, _] = default_size(Some(*selected));
        let symbols = multicad_core::model::track_door_plan_symbols(*selected, width, 200.);
        super::show_plan_symbols(ui, symbols, width);
        ui.small(localization::text(match selected {
            TrackDoorStyle::SlideStart | TrackDoorStyle::SlideEnd => {
                "The arrow follows the direction of travel along the wall."
            }
            TrackDoorStyle::BiParting => "The leaves slide apart from the center.",
            TrackDoorStyle::Bypass => "The leaves slide past each other on separate tracks.",
            TrackDoorStyle::RollerInside => {
                "The roll is on the left looking from wall start to end."
            }
            TrackDoorStyle::RollerOutside => {
                "The roll is on the right looking from wall start to end."
            }
            TrackDoorStyle::Sectional => "The panels rise and travel overhead on the inside.",
        }));
    }
    before != *style
}

impl OpeningPanel {
    pub(super) fn sync_door_type(&mut self, document: &Document) {
        let Some(saved) = self.selected_type(document) else {
            return;
        };
        self.track = track_style(&saved.kind);
        if !self.sized {
            for (field, dim) in [
                (&mut self.width, saved.width),
                (&mut self.height, saved.height),
                (&mut self.sill, saved.sill),
            ] {
                if let Ok(value) = DimensionField::from_dimension(&dim, "mm") {
                    *field = value;
                }
            }
        }
    }

    pub(super) fn change_mechanism(&mut self, document: &Document, next: Option<TrackDoorStyle>) {
        // Preserve the actual dimensions of an existing opening, including
        // formulas. Only replace untouched presets during new placement.
        let previous = self.track;
        if self.editing.is_none() && !self.sized {
            for ((field, old), new) in [&mut self.width, &mut self.height]
                .into_iter()
                .zip(default_size(previous))
                .zip(default_size(next))
            {
                if field.resolve(document).is_ok_and(|dim| dim == length(old)) {
                    field.set_exact_literal(new, "mm");
                }
            }
        }
        self.opening_type = None;
        self.door_orientation = None;
        self.track = next;
        self.sized = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn door_picker_offers_all_mechanisms_and_can_switch_between_families() {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|style| style.animation_time = 0.);
        let frame = |value: &mut Option<TrackDoorStyle>, events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(350., 650.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    picker(ui, value);
                },
            );
            out.textures_delta.clear();
            out.shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    egui::Shape::Text(t) => {
                        Some((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let click = |value: &mut Option<TrackDoorStyle>, target, popup| {
            frame(value, vec![]);
            let texts = frame(value, vec![]);
            if popup {
                for option in MECHANISMS {
                    assert!(
                        texts.iter().any(|(text, _)| text == label(option)),
                        "Missing {option:?} in {texts:?}"
                    );
                }
            }
            let pos = texts
                .iter()
                .find(|(text, _)| text == label(target))
                .unwrap()
                .1;
            for pressed in [true, false] {
                frame(
                    value,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        let mut current = None;
        for next in [
            Some(TrackDoorStyle::BiParting),
            Some(TrackDoorStyle::RollerOutside),
            Some(TrackDoorStyle::Sectional),
            None,
        ] {
            let previous = current;
            click(&mut current, previous, false);
            click(&mut current, next, true);
            assert_eq!(current, next);
        }
    }
}

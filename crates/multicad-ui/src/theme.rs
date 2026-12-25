//! Shared application surfaces and gutters; workspace accents remain independent.
use eframe::egui::{self, Color32, Stroke};
pub const GUTTER: i8 = 8;
/// Width of every Project and Export sidebar, so switching between Project
/// details, Materials and Export never moves a sidebar edge.
pub const SIDEBAR_WIDTH: f32 = 336.;
/// Inner margin of every Project and Export sidebar.
pub const SIDEBAR_MARGIN: i8 = 12;
/// Inner margin of the content between Project and Export sidebars.
pub const CONTENT_MARGIN: eframe::egui::Margin = eframe::egui::Margin::symmetric(18, 16);
pub const PANEL: Color32 = Color32::from_rgb(29, 35, 45);
pub const SURFACE: Color32 = Color32::from_rgb(33, 40, 51);
pub const BORDER: Color32 = Color32::from_rgb(60, 75, 94);
pub fn configure(ctx: &egui::Context) {
    // Application handles and persists these shortcuts, including scale limits.
    ctx.options_mut(|options| options.zoom_with_keyboard = false);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = PANEL;
        v.window_fill = SURFACE;
        v.extreme_bg_color = Color32::from_rgb(21, 27, 35);
        v.faint_bg_color = SURFACE;
        v.widgets.noninteractive.bg_fill = PANEL;
        v.widgets.noninteractive.weak_bg_fill = PANEL;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1., BORDER);
        v.widgets.inactive.bg_fill = SURFACE;
        v.widgets.inactive.weak_bg_fill = SURFACE;
        v.widgets.inactive.bg_stroke = Stroke::new(1., BORDER);
        v.widgets.hovered.bg_fill = Color32::from_rgb(43, 56, 73);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(43, 56, 73);
        v.widgets.hovered.bg_stroke = Stroke::new(1., Color32::from_rgb(99, 127, 158));
        v.widgets.active.bg_fill = Color32::from_rgb(49, 69, 91);
        style.interaction.tooltip_delay = 0.18;
    });
}

/// Give standard sidebar actions a raised surface. Text fields use the
/// separate text-edit background, while buttons with explicit fills keep them.
pub(crate) fn sidebar_buttons(ui: &mut egui::Ui) {
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive.weak_bg_fill = Color32::from_rgb(46, 59, 75);
    widgets.hovered.weak_bg_fill = Color32::from_rgb(55, 74, 95);
    widgets.active.weak_bg_fill = Color32::from_rgb(64, 87, 111);
}

pub fn input_frame() -> egui::Frame {
    egui::Frame::new()
        .inner_margin(3)
        .stroke(Stroke::new(0.5, BORDER))
        .corner_radius(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_action_has_its_own_fill_and_keeps_native_interaction_states() {
        let ctx = egui::Context::default();
        configure(&ctx);
        let mut value = String::new();
        let mut draw = |events| {
            let mut action = None;
            let mut fields = [egui::Pos2::ZERO; 4];
            let output = ctx.run_ui(
                egui::RawInput {
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.vertical(|ui| {
                        sidebar_buttons(ui);
                        let button = crate::controls::inspector_action(ui, "Rename…", true);
                        fields[0] = button.rect.center();
                        action = Some(button.id);
                        fields[1] = ui
                            .add(crate::controls::inspector_text_edit(&mut value))
                            .rect
                            .center();
                        fields[2] = ui
                            .add(egui::Button::new("Cancel").fill(Color32::WHITE))
                            .rect
                            .center();
                    });
                    fields[3] = ui.button("Outside sidebar").rect.center();
                },
            );
            (output, action.expect("an action response"), fields)
        };
        let painted_fill = |output: &egui::FullOutput, point| {
            output
                .shapes
                .iter()
                .rev()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill != Color32::TRANSPARENT
                            && rect.rect.contains(point)
                            && shape.clip_rect.contains(point) =>
                    {
                        Some(rect.fill)
                    }
                    _ => None,
                })
        };

        draw(vec![]).0.drop_without_applying_deltas();
        let (idle, action, fields) = draw(vec![]);
        let [button, field, secondary, outside] = fields;
        let idle_fill = painted_fill(&idle, button).expect("a filled sidebar button");
        assert_eq!(idle_fill, Color32::from_rgb(46, 59, 75));
        assert_eq!(
            painted_fill(&idle, field),
            Some(ctx.global_style().visuals.text_edit_bg_color())
        );
        assert_eq!(painted_fill(&idle, secondary), Some(Color32::WHITE));
        assert_eq!(painted_fill(&idle, outside), Some(SURFACE));
        idle.drop_without_applying_deltas();

        draw(vec![egui::Event::PointerMoved(button)])
            .0
            .drop_without_applying_deltas();
        let (hovered, ..) = draw(vec![]);
        assert_eq!(
            painted_fill(&hovered, button),
            Some(Color32::from_rgb(55, 74, 95))
        );
        hovered.drop_without_applying_deltas();

        draw(vec![egui::Event::PointerButton {
            pos: button,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }])
        .0
        .drop_without_applying_deltas();
        let (pressed, ..) = draw(vec![]);
        assert_eq!(
            painted_fill(&pressed, button),
            Some(Color32::from_rgb(64, 87, 111))
        );
        pressed.drop_without_applying_deltas();

        draw(vec![
            egui::Event::PointerButton {
                pos: button,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerGone,
        ])
        .0
        .drop_without_applying_deltas();
        ctx.memory_mut(|memory| memory.request_focus(action));
        draw(vec![]).0.drop_without_applying_deltas();
        let (focused, ..) = draw(vec![]);
        assert_eq!(
            painted_fill(&focused, button),
            Some(Color32::from_rgb(64, 87, 111))
        );
        focused.drop_without_applying_deltas();
    }
}

use crate::{controls, localization::text};
use eframe::egui::{
    self, Color32, DragValue, Popup, PopupCloseBehavior, Rect, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, WidgetType,
    ecolor::{Hsva, HsvaGamma},
    epaint::{Mesh, Shape},
    pos2, vec2,
};

pub(crate) fn edit(ui: &mut Ui, rgb: &mut [u8; 3]) -> bool {
    edit_labeled(ui, rgb, "Hex color")
}

pub(super) fn edit_labeled(ui: &mut Ui, rgb: &mut [u8; 3], label: &'static str) -> bool {
    let before = *rgb;
    let field = ui.make_persistent_id("hex-color");
    let [r, g, b] = *rgb;
    let mut hex = ui
        .data(|data| data.get_temp::<String>(field))
        .unwrap_or_else(|| format!("#{r:02X}{g:02X}{b:02X}"));

    ui.horizontal(|ui| {
        let text_style = egui::TextStyle::Monospace;
        let text_height = ui.text_style_height(&text_style)
            + ui.spacing().extra_text_line_spacing
            + controls::INSPECTOR_TEXT_MARGIN.sum().y;
        let height = ui.spacing().interact_size.y.max(text_height);
        let (swatch, button) = ui.allocate_exact_size(vec2(height, height), Sense::click());
        let choose = text("Choose color");
        button
            .widget_info(|| WidgetInfo::labeled(WidgetType::ColorButton, ui.is_enabled(), choose));
        let button = button.on_hover_text(choose);
        let input = ui.add(
            controls::inspector_text_edit(&mut hex)
                .id(field)
                .desired_width(80.)
                .min_size(vec2(0., height))
                .font(text_style)
                .hint_text("#RRGGBB"),
        );
        input
            .ctx
            .accesskit_node_builder(input.id, |node| node.set_label(text(label)));
        let parsed = hex_color(&hex);
        if input.changed()
            && let Some(color) = parsed
        {
            *rgb = color;
        }
        let focused = input.has_focus();
        input.on_hover_text(if parsed.is_some() {
            text(label)
        } else {
            text("Enter six hexadecimal digits.")
        });

        let popup = button.id.with("picker");
        let before_picker = *rgb;
        Popup::menu(&button)
            .id(popup)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| picker(ui, rgb));
        ui.data_mut(|data| {
            if focused && *rgb == before_picker {
                data.insert_temp(field, hex);
            } else {
                data.remove::<String>(field);
            }
        });

        let visuals = ui.style().interact(&button);
        ui.painter()
            .rect_filled(swatch, visuals.corner_radius, swatch_color(*rgb));
        ui.painter().rect_stroke(
            swatch,
            visuals.corner_radius,
            visuals.fg_stroke,
            StrokeKind::Inside,
        );
    });
    *rgb != before
}

fn hex_color(value: &str) -> Option<[u8; 3]> {
    let digits = value.trim();
    let digits = digits.strip_prefix('#').unwrap_or(digits);
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

fn swatch_color([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn hsv_color(rgb: [u8; 3]) -> HsvaGamma {
    HsvaGamma::from(Hsva::from_srgb(rgb))
}

fn picker(ui: &mut Ui, rgb: &mut [u8; 3]) {
    const PLANE_SIZE: f32 = 144.;
    let id = ui.id().with("picker-color");
    // Keep an explicit hue through gray or black, where RGB cannot encode it.
    let mut hsv = ui
        .data(|data| data.get_temp::<([u8; 3], HsvaGamma)>(id))
        .filter(|(last, _)| last == rgb)
        .map_or_else(|| hsv_color(*rgb), |(_, hsv)| hsv);
    ui.horizontal_top(|ui| {
        let (plane, response) =
            ui.allocate_exact_size(vec2(PLANE_SIZE, PLANE_SIZE), Sense::click_and_drag());
        if let Some(pointer) = response.interact_pointer_pos() {
            hsv.s = ((pointer.x - plane.left()) / plane.width()).clamp(0., 1.);
            hsv.v = ((plane.bottom() - pointer.y) / plane.height()).clamp(0., 1.);
        }
        let value_and_saturation = text("Saturation and value");
        response.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Other, ui.is_enabled(), value_and_saturation)
        });
        response.on_hover_text(value_and_saturation);

        let (hue, response) =
            ui.allocate_exact_size(vec2(20., PLANE_SIZE), Sense::click_and_drag());
        if let Some(pointer) = response.interact_pointer_pos() {
            hsv.h = ((pointer.y - hue.top()) / hue.height()).clamp(0., 1.);
        }
        response.widget_info(|| WidgetInfo::slider(ui.is_enabled(), f64::from(hsv.h), text("Hue")));
        response.on_hover_text(text("Hue"));

        *rgb = Hsva::from(hsv).to_srgb();
        ui.vertical(|ui| {
            ui.set_width(82.);
            if numeric_color(ui, rgb) {
                hsv = hsv_color(*rgb);
            }
            egui::color_picker::show_color(ui, swatch_color(*rgb), vec2(82., 16.));
        });

        paint_gradient(ui, plane, [12, 12], |s, y| {
            HsvaGamma {
                s,
                v: 1. - y,
                ..hsv
            }
            .into()
        });
        paint_gradient(ui, hue, [1, 6], |_, h| {
            HsvaGamma {
                h,
                s: 1.,
                v: 1.,
                a: 1.,
            }
            .into()
        });
        let selection = plane.lerp_inside(vec2(hsv.s, 1. - hsv.v));
        let marker_y = egui::lerp(hue.y_range(), hsv.h);
        for stroke in [
            Stroke::new(3., Color32::BLACK),
            Stroke::new(1., Color32::WHITE),
        ] {
            ui.painter().circle_stroke(selection, 4., stroke);
            ui.painter().line_segment(
                [pos2(hue.left(), marker_y), pos2(hue.right(), marker_y)],
                stroke,
            );
        }
    });
    ui.data_mut(|data| data.insert_temp(id, (*rgb, hsv)));
}

fn numeric_color(ui: &mut Ui, rgb: &mut [u8; 3]) -> bool {
    use egui::style::NumericColorSpace;
    let mut color_space = ui.style().visuals.numeric_color_space;
    if color_space.toggle_button_ui(ui).changed() {
        ui.ctx()
            .all_styles_mut(|style| style.visuals.numeric_color_space = color_space);
    }
    let before = *rgb;
    let clipboard = match color_space {
        NumericColorSpace::GammaByte => {
            for (name, value) in ["R", "G", "B"].into_iter().zip(rgb.iter_mut()) {
                ui.add(DragValue::new(value).speed(0.5).prefix(format!("{name} ")));
            }
            let [r, g, b] = *rgb;
            format!("{r}, {g}, {b}")
        }
        NumericColorSpace::Linear => {
            let [mut r, mut g, mut b, _] = Hsva::from_srgb(*rgb).to_rgba_unmultiplied();
            let mut changed = false;
            for (name, value) in [("R", &mut r), ("G", &mut g), ("B", &mut b)] {
                changed |= ui
                    .add(
                        DragValue::new(value)
                            .speed(0.003)
                            .range(0.0..=1.0)
                            .max_decimals(3)
                            .prefix(format!("{name} ")),
                    )
                    .changed();
            }
            if changed {
                *rgb = Hsva::from_rgb([r, g, b]).to_srgb();
            }
            format!("{r:.03}, {g:.03}, {b:.03}")
        }
    };
    if ui.button(text("Copy color")).clicked() {
        ui.copy_text(clipboard);
    }
    *rgb != before
}

fn paint_gradient(
    ui: &Ui,
    rect: Rect,
    [columns, rows]: [u32; 2],
    color: impl Fn(f32, f32) -> Color32,
) {
    let mut mesh = Mesh::default();
    for row in 0..=rows {
        let y = row as f32 / rows as f32;
        for column in 0..=columns {
            let x = column as f32 / columns as f32;
            mesh.colored_vertex(rect.lerp_inside(vec2(x, y)), color(x, y));
        }
    }
    for row in 0..rows {
        for column in 0..columns {
            let i = row * (columns + 1) + column;
            let next_row = i + columns + 1;
            mesh.add_triangle(i, i + 1, next_row);
            mesh.add_triangle(i + 1, next_row + 1, next_row);
        }
    }
    ui.painter().add(Shape::mesh(mesh));
}

//! Legend settings change only the mapping from displacement to color.
use super::{NumericField, controls, egui, text};
use multicad_core::simulation::{DisplacementPalette as Palette, DisplacementScale};

pub(super) fn stops(palette: Palette) -> [[u8; 4]; 5] {
    match palette {
        Palette::Spectrum => [
            [47, 116, 232, 255],
            [43, 199, 217, 255],
            [110, 213, 147, 255],
            [251, 203, 74, 255],
            [242, 83, 60, 255],
        ],
        Palette::Viridis => [
            [68, 1, 84, 255],
            [59, 82, 139, 255],
            [33, 145, 140, 255],
            [94, 201, 98, 255],
            [253, 231, 37, 255],
        ],
        Palette::Inferno => [
            [0, 0, 4, 255],
            [87, 16, 110, 255],
            [188, 55, 84, 255],
            [249, 142, 9, 255],
            [252, 255, 164, 255],
        ],
        Palette::Grayscale => [24, 80, 136, 192, 248].map(|v| [v, v, v, 255]),
    }
}

fn name(palette: Palette) -> &'static str {
    text(match palette {
        Palette::Spectrum => "Blue to red",
        Palette::Viridis => "Viridis",
        Palette::Inferno => "Inferno",
        Palette::Grayscale => "Grayscale",
    })
}

pub(super) fn ramp(palette: Palette, t: f64) -> [u8; 4] {
    let stops = stops(palette);
    let i = t.clamp(0., 1.) * 4.;
    let n = (i as usize).min(3);
    std::array::from_fn(|j| {
        let start = stops[n][j] as f64;
        (start + (stops[n + 1][j] as f64 - start) * (i - n as f64)).round() as u8
    })
}

#[derive(Default)]
pub(super) struct Editor {
    draft: Option<[f64; 2]>,
    errors: [Option<String>; 2],
}

impl Editor {
    pub(super) fn valid(&self) -> bool {
        self.errors.iter().all(Option::is_none)
            && self.draft.is_none_or(DisplacementScale::valid_range)
    }
    pub(super) fn show(&mut self, ui: &mut egui::Ui, scale: &mut DisplacementScale, peak: f64) {
        let label = ui.label(text("Color scale"));
        controls::inspector_combo(ui, "displacement-colors")
            .selected_text(name(scale.palette))
            .show_ui(ui, |ui| {
                for choice in [
                    Palette::Spectrum,
                    Palette::Viridis,
                    Palette::Inferno,
                    Palette::Grayscale,
                ] {
                    ui.selectable_value(&mut scale.palette, choice, name(choice));
                }
            })
            .response
            .labelled_by(label.id);
        let mut automatic = scale.range_mm.is_none();
        if ui
            .checkbox(&mut automatic, text("Automatic range"))
            .changed()
        {
            *self = Self::default();
            // Start the editable range with a short, inclusive upper bound.
            let upper = if peak <= 0. {
                1.
            } else if (0.001..1e6).contains(&peak) {
                (peak * 1000.).ceil() / 1000.
            } else {
                peak
            };
            scale.range_mm = (!automatic).then_some([0., upper]);
        }
        let Some(range) = scale.range_mm else {
            return;
        };
        let draft = self.draft.get_or_insert(range);
        ui.columns(2, |cols| {
            for (i, key) in ["Minimum", "Maximum"].iter().enumerate() {
                NumericField::new(text(key), "mm").draft_value(
                    &mut cols[i],
                    &mut draft[i],
                    &mut self.errors[i],
                );
            }
        });
        if self.valid() {
            scale.range_mm = self.draft;
        } else {
            ui.colored_label(
                ui.visuals().error_fg_color,
                text("Use a nonnegative minimum and a larger maximum."),
            );
        }
    }
}

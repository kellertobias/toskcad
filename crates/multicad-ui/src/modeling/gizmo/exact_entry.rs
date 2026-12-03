use super::{GizmoBasis, Handle, PlacementViewport, math};
use crate::{egui, localization, preferences};
use multicad_core::{
    model::NumericTransform,
    parameters::{EvaluatedParameters, LengthUnit},
};

const VISIBLE: &str = "exact-gizmo-entry-rendered-frame";

pub(crate) fn exact_gizmo_entry_open(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<u64>(egui::Id::new(VISIBLE)))
        .is_some_and(|frame| ctx.cumulative_frame_nr().saturating_sub(frame) <= 1)
}

pub(super) enum Outcome {
    Editing,
    Dismissed(Option<egui::PointerButton>),
    Staged(Box<NumericTransform>),
}

pub(super) struct ExactEntry {
    handle: Handle,
    source: NumericTransform,
    basis: GizmoBasis,
    rotation_reference: Option<(math::Point, f64)>,
    anchor: egui::Pos2,
    id: egui::Id,
    bounds: Option<egui::Rect>,
    unit: LengthUnit,
    current: Option<f64>,
    text: String,
    error: Option<String>,
    focus: bool,
}

impl ExactEntry {
    pub(super) fn new(
        ui: &egui::Ui,
        handle: Handle,
        source: NumericTransform,
        basis: GizmoBasis,
        anchor: egui::Pos2,
        parameters: &EvaluatedParameters,
        rotation_reference: Option<(math::Point, f64)>,
    ) -> Self {
        let unit = preferences::length_unit();
        let current =
            math::exact_display_value(&source, parameters, basis, handle, unit, rotation_reference)
                .ok();
        Self {
            handle,
            source,
            basis,
            rotation_reference,
            anchor,
            id: ui.make_persistent_id("exact-gizmo-entry"),
            bounds: None,
            unit,
            current,
            text: String::new(),
            error: None,
            focus: true,
        }
    }

    pub(super) fn handle(&self) -> Handle {
        self.handle
    }

    fn field_id(&self) -> egui::Id {
        self.id.with("number")
    }

    pub(super) fn close(&self, ctx: &egui::Context) {
        ctx.data_mut(|data| data.remove::<u64>(egui::Id::new(VISIBLE)));
        ctx.memory_mut(|memory| memory.surrender_focus(self.field_id()));
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        input: &PlacementViewport<'_>,
        source: &NumericTransform,
        parameters: &EvaluatedParameters,
        rotation_reference: Option<(math::Point, f64)>,
    ) -> Outcome {
        if !ui.is_enabled()
            || self.source != *source
            || self.basis != input.basis
            || matches!(self.handle, Handle::Rotate(_))
                && self.rotation_reference != rotation_reference
        {
            return Outcome::Dismissed(None);
        }
        let ctx = ui.ctx();
        let outside_press = self.bounds.and_then(|bounds| {
            ctx.input(|input| {
                input.events.iter().find_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed: true,
                        ..
                    } if !bounds.contains(*pos) => Some(*button),
                    _ => None,
                })
            })
        });
        if outside_press.is_some() {
            return Outcome::Dismissed(outside_press);
        }

        let field_id = self.field_id();
        let field_focused = ctx.memory(|memory| memory.has_focus(field_id));
        let (mut stage, mut cancel) = ctx.input_mut(|input| {
            let mut stage = false;
            let mut cancel = false;
            input.events.retain(|event| {
                match event {
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        ..
                    } => cancel = true,
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        modifiers,
                        pressed: true,
                        repeat: false,
                        ..
                    } if field_focused && !modifiers.any() => stage = true,
                    _ => return true,
                }
                false
            });
            (stage, cancel)
        });
        if cancel {
            return Outcome::Dismissed(None);
        }

        let frame = ctx.cumulative_frame_nr();
        ctx.data_mut(|data| data.insert_temp(egui::Id::new(VISIBLE), frame));
        let bounds = input.rect.shrink(6.);
        let width = (bounds.width() - 18.).clamp(1., 190.);
        let label = localization::text(self.handle.exact_label().expect("numeric handle"));
        let unit = if matches!(self.handle, Handle::Rotate(_)) {
            "°"
        } else {
            self.unit.symbol()
        };
        let area = egui::Area::new(self.id)
            .order(egui::Order::Foreground)
            .fixed_pos(self.anchor + egui::vec2(12., 12.))
            .constrain_to(bounds)
            .default_size([width + 18., 104.])
            .fade_in(false)
            .show(ctx, |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(bounds));
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(width);
                    let caption = ui.label(egui::RichText::new(label).strong());
                    if let Some(value) = self.current {
                        ui.small(localization::localized_format!(
                            "Current value {value:.3} {unit}",
                            "Aktueller Wert {value:.3} {unit}"
                        ));
                    }
                    ui.small(localization::text(
                        "Enter a value to set it. Add a plus or minus to adjust it.",
                    ));
                    let field = ui
                        .add(
                            egui::TextEdit::singleline(&mut self.text)
                                .id(field_id)
                                .hint_text("50, +10, −5")
                                .desired_width(ui.available_width())
                                .return_key(None),
                        )
                        .labelled_by(caption.id);
                    if ui.is_visible() && std::mem::take(&mut self.focus) {
                        field.request_focus();
                    }
                    if field.changed() {
                        self.error = None;
                    }
                    if let Some(error) = &self.error {
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            localization::feedback(error),
                        );
                    }
                    ui.horizontal_wrapped(|ui| {
                        stage |= ui
                            .add_enabled(
                                !self.text.trim().is_empty(),
                                egui::Button::new(localization::text("Stage")),
                            )
                            .clicked();
                        cancel |= ui.button(localization::text("Cancel")).clicked();
                    });
                });
            });
        self.bounds = Some(area.response.rect.intersect(bounds));
        if cancel {
            return Outcome::Dismissed(None);
        }
        if stage && !self.text.trim().is_empty() {
            match math::exact_transform(
                &self.source,
                parameters,
                self.basis,
                self.handle,
                &self.text,
                self.unit,
                self.rotation_reference,
            ) {
                Ok(transform) => return Outcome::Staged(Box::new(transform)),
                Err(error) => {
                    self.error = Some(error);
                    self.focus = true;
                    ctx.request_repaint();
                }
            }
        }
        Outcome::Editing
    }
}

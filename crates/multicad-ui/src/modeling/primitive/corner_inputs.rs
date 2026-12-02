use crate::{
    camera::Camera, egui, modeling::dimension::DimensionField, numeric_field::unit_symbol,
};
use multicad_core::{commands::Session, document::EntityId};

#[derive(Default)]
pub(in crate::modeling) struct CornerInputs {
    corner: Option<usize>,
    focus_first: bool,
    bounds: Option<egui::Rect>,
    /// One of these inputs owned keyboard focus in the last shown frame, so
    /// Escape belongs to this editor rather than to an Inspector field.
    focused: bool,
}

pub(in crate::modeling) struct CornerField<'a> {
    pub label: &'static str,
    pub value: &'a mut DimensionField,
}

#[derive(Default)]
pub(in crate::modeling) struct CornerEdit {
    pub changed: bool,
    pub confirm: bool,
}

impl CornerInputs {
    pub(in crate::modeling) fn open(&mut self, corner: usize) {
        self.corner = Some(corner);
        self.focus_first = true;
    }

    pub(in crate::modeling) fn active(&self) -> bool {
        self.corner.is_some()
    }

    pub(in crate::modeling) fn focused(&self) -> bool {
        self.corner.is_some() && self.focused
    }

    pub(in crate::modeling) fn close(&mut self) {
        *self = Self::default();
    }

    pub(in crate::modeling) fn contains_pointer(&self, position: egui::Pos2) -> bool {
        self.bounds.is_some_and(|bounds| bounds.contains(position))
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::modeling) fn show(
        &mut self,
        ui: &mut egui::Ui,
        body: EntityId,
        viewport: egui::Rect,
        camera: Camera,
        corners: [[f64; 3]; 8],
        session: &Session,
        fields: &mut [CornerField<'_>],
        notes: &[String],
        show_explanation: bool,
    ) -> CornerEdit {
        let Some(corner) = self.corner.and_then(|index| corners.get(index)) else {
            return CornerEdit::default();
        };
        let bounds = viewport.shrink(6.);
        if bounds.width() < 28. || bounds.height() < 32. || fields.is_empty() {
            self.bounds = None;
            return CornerEdit::default();
        }
        let projected = camera.project(corner.map(|value| value as f32), viewport);
        let anchor = if projected.iter().all(|value| value.is_finite())
            && (!camera.perspective || projected[2] > 0.)
        {
            egui::pos2(projected[0], projected[1])
        } else {
            viewport.center()
        };
        let id = egui::Id::new(("primitive-corner-editor", body));
        let width = (bounds.width() - 18.).min(166.);
        let explanation_height = (bounds.height() * 0.22).min(60.);
        let max_fields_height = (bounds.height() - 44. - explanation_height).clamp(1., 190.);
        let mut edit = CornerEdit::default();
        let mut done = false;
        let popup = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .fixed_pos(anchor + egui::vec2(12., 12.))
            .constrain_to(bounds)
            .default_size([
                width + 18.,
                (max_fields_height + 44. + explanation_height).min(bounds.height()),
            ])
            .enabled(ui.is_enabled())
            .fade_in(false)
            .show(ui.ctx(), |ui| {
                let first =
                    ui.is_enabled() && ui.is_visible() && std::mem::take(&mut self.focus_first);
                let (selected, confirm) = if ui.is_enabled() && ui.is_visible() {
                    corner_keys(ui, id, fields, first)
                } else {
                    (None, false)
                };
                egui::Frame::popup(ui.style())
                    .inner_margin(8)
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.horizontal(|ui| {
                            ui.strong(crate::localization::text("Dimensions"));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    done =
                                        ui.small_button(crate::localization::text("Done")).clicked()
                                },
                            );
                        });
                        let mut first_error = None;
                        let mut focused_error = None;
                        egui::ScrollArea::vertical()
                            .id_salt(id.with("fields"))
                            .auto_shrink([false, true])
                            .min_scrolled_height(max_fields_height)
                            .max_height(max_fields_height)
                            .show(ui, |ui| {
                                for (index, field) in fields.iter_mut().enumerate() {
                                    let field_id = id.with(field.label);
                                    let error = field.value.validate_positive_length(session).err();
                                    let mut label =
                                        egui::RichText::new(crate::localization::text(field.label));
                                    if error.is_some() {
                                        label = label.strong().color(ui.visuals().error_fg_color);
                                    }
                                    let label = ui.label(label);
                                    let unit = egui::RichText::new(
                                        unit_symbol(field.value.unit()).to_owned(),
                                    )
                                    .color(ui.visuals().weak_text_color());
                                    let input = ui
                                        .add(
                                            egui::TextEdit::singleline(&mut field.value.text)
                                                .id(field_id)
                                                .desired_width(ui.available_width())
                                                .min_size(egui::vec2(
                                                    0.,
                                                    ui.spacing().interact_size.y,
                                                ))
                                                .suffix(unit)
                                                .hint_text(crate::localization::text(
                                                    "Length or =$parameter",
                                                ))
                                                .lock_focus(true)
                                                .return_key(None),
                                        )
                                        .labelled_by(label.id);
                                    if selected.or(first.then_some(0)) == Some(index) {
                                        ui.scroll_to_rect(label.rect.union(input.rect), None);
                                    }
                                    edit.changed |= input.changed();
                                    let error = if input.changed() {
                                        field.value.validate_positive_length(session).err()
                                    } else {
                                        error
                                    };
                                    if let Some(error) = error {
                                        ui.ctx().accesskit_node_builder(input.id, |node| {
                                            node.set_invalid(egui::accesskit::Invalid::True);
                                        });
                                        if input.has_focus() || selected == Some(index) {
                                            focused_error = Some((field.label, error.clone()));
                                        }
                                        first_error.get_or_insert((field.label, error));
                                    }
                                }
                                // Read-only values say where they are controlled.
                                for note in notes {
                                    ui.add(
                                        egui::Label::new(egui::RichText::new(note).small().weak())
                                            .wrap(),
                                    );
                                }
                            });
                        edit.confirm = confirm && first_error.is_none();
                        if show_explanation
                            && let Some((label, error)) = focused_error.or(first_error)
                        {
                            let label = crate::localization::text(label);
                            let message = crate::localization::text(&error);
                            egui::ScrollArea::vertical()
                                .id_salt(id.with("validation"))
                                .max_height(explanation_height)
                                // The previous Area size might have no space for a new error.
                                // Give the scroll area room to measure its content this pass.
                                .min_scrolled_height(explanation_height)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(format!("{label} · {message}"))
                                                .small()
                                                .color(ui.visuals().error_fg_color),
                                        )
                                        .wrap(),
                                    );
                                });
                        }
                        if let Some(index) = selected {
                            focus_field(ui, id, &fields[index]);
                        }
                    });
            });
        self.bounds = Some(popup.response.rect.intersect(bounds));
        self.focused = ui.memory(|memory| {
            fields
                .iter()
                .any(|field| memory.has_focus(id.with(field.label)))
        });
        if done {
            self.close();
        }
        edit
    }
}

fn corner_keys(
    ui: &mut egui::Ui,
    id: egui::Id,
    fields: &[CornerField<'_>],
    first: bool,
) -> (Option<usize>, bool) {
    let focused = ui.memory(|memory| {
        fields
            .iter()
            .position(|field| memory.has_focus(id.with(field.label)))
    });
    let Some(mut index) = (if first { Some(0) } else { focused }) else {
        return (None, false);
    };
    if first {
        focus_field(ui, id, &fields[index]);
    }
    let mut change_focus = false;
    let mut confirm = false;
    ui.input_mut(|input| {
        input.events.retain(|event| {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            match key {
                egui::Key::Tab if !modifiers.any() || modifiers.shift_only() => {
                    let step = if modifiers.shift { fields.len() - 1 } else { 1 };
                    index = (index + step) % fields.len();
                    change_focus = true;
                    false
                }
                egui::Key::Enter if !modifiers.any() => {
                    confirm = true;
                    false
                }
                _ => true,
            }
        });
    });
    if change_focus {
        // Keep any text in this input frame on the field that owned it before
        // Tab. egui's default focus direction must not run during that edit.
        ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    (change_focus.then_some(index), confirm)
}

fn focus_field(ui: &egui::Ui, id: egui::Id, field: &CornerField<'_>) {
    let field_id = id.with(field.label);
    ui.memory_mut(|memory| memory.request_focus(field_id));
    let mut state = egui::TextEdit::load_state(ui.ctx(), field_id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(field.value.text.chars().count()),
        )));
    egui::TextEdit::store_state(ui.ctx(), field_id, state);
    ui.ctx().request_repaint();
}

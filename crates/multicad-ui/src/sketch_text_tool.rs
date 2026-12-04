//! Sketch text placement and in-place editing through the solver transaction.
use super::*;
use multicad_core::constraint_sketch::text::{
    SketchText, TextAlignment, TextAnchor, TextFont, TextOperation, TextStyle, text_at,
};

/// Inspector state of the Text tool; never canonical source.
pub(super) struct TextTool {
    pub draft: TextStyle,
    /// Existing text element being edited, if any.
    pub editing: Option<SketchText>,
}
impl Default for TextTool {
    fn default() -> Self {
        let mut draft = TextStyle::new("Text", 5., [0., 0.]);
        // The anchor defaults to the block center, as the user asked for a
        // text size and its center position.
        draft.anchor = TextAnchor::Center;
        draft.alignment = TextAlignment::Center;
        Self {
            draft,
            editing: None,
        }
    }
}

const SELECTED: Color32 = Color32::from_rgb(255, 176, 64);

impl SketchEditor {
    fn sketch_texts(&self, session: &Session) -> Vec<SketchText> {
        self.selected
            .and_then(|id| shape_list::canonical(session.document(), id))
            .map(|source| source.sketch.texts)
            .unwrap_or_default()
    }
    /// Open a placed text in the Text Inspector for editing.
    pub(super) fn open_text(&mut self, text: &SketchText) {
        if self.tool != Some(DrawTool::Text)
            && let Err(error) = self.set_tool(DrawTool::Text)
        {
            self.message = error;
            return;
        }
        if self.text_tool.editing.as_ref() != Some(text) {
            self.text_tool.draft = text.style.clone();
            self.text_tool.editing = Some(text.clone());
        }
        self.select_element(Some(shape_list::ElementKey::Text(text.id)));
        self.message = crate::localization::text("Editing selected text").into();
    }

    pub(super) fn clear_text_edit(&mut self) {
        if let Some(text) = self.text_tool.editing.take() {
            self.text_tool.draft = text.style;
        }
        if matches!(self.shape, Some(shape_list::ElementKey::Text(_))) {
            self.select_element(None);
        }
    }
    /// Click selection: a click on a glyph outline (`curve` is one of a
    /// text's derived contours) or inside a letter selects that text, switches
    /// to the Text tool and opens it for editing. Returns whether it did.
    pub(super) fn select_text_at(
        &mut self,
        session: &Session,
        curve: Option<EntityId>,
        point: Option<[f64; 2]>,
    ) -> bool {
        let texts = self.sketch_texts(session);
        let hit = curve
            .and_then(|curve| texts.iter().find(|t| t.owns_contour(curve)).map(|t| t.id))
            .or_else(|| point.and_then(|point| text_at(&texts, point)));
        let Some(text) = hit.and_then(|id| texts.into_iter().find(|t| t.id == id)) else {
            return false;
        };
        self.open_text(&text);
        true
    }
    pub(super) fn text_tool_ui(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        if let Some(id) = self.text_tool.editing.as_ref().map(|text| text.id) {
            let current = self
                .sketch_texts(session)
                .into_iter()
                .find(|text| text.id == id);
            match current {
                Some(text) if self.text_tool.editing.as_ref() != Some(&text) => {
                    self.open_text(&text)
                }
                None => self.clear_text_edit(),
                _ => {}
            }
        }
        let text = crate::localization::text;
        ui.small(text(if self.text_tool.editing.is_some() {
            "Editing selected text"
        } else {
            "Click in the sketch to place new text"
        }));
        let draft = &mut self.text_tool.draft;
        let caption = ui.label(text("Text content"));
        ui.add(
            egui::TextEdit::multiline(&mut draft.text)
                .desired_rows(2)
                .desired_width(180.),
        )
        .labelled_by(caption.id)
        .on_hover_text(text(
            "Printable ASCII or ÄÖÜäöüßéèàç°±µ · Enter starts a new line",
        ));
        ui.horizontal(|ui| {
            ui.label(crate::localization::text("Font"));
            egui::ComboBox::from_id_salt("sketch-text-font")
                .selected_text(draft.font.label())
                .show_ui(ui, |ui| {
                    for font in TextFont::ALL {
                        ui.selectable_value(&mut draft.font, font, font.label());
                    }
                });
        })
        .response
        .on_hover_text(crate::localization::text(
            "Bundled vector outline fonts: Cantarell (proportional, OFL) or Hack (monospaced)",
        ));
        crate::numeric_field::NumericField::new(crate::localization::text("Size"), "mm")
            .id(ui.make_persistent_id("sketch-text-size"))
            .help("Cap height: the height of capital letters such as H")
            .value(ui, &mut draft.height_mm, 0.1..=10_000.0);
        ui.horizontal(|ui| {
            ui.label(crate::localization::text("Anchor"));
            egui::Grid::new("sketch-text-anchor")
                .spacing([2., 2.])
                .show(ui, |ui| {
                    for (index, anchor) in TextAnchor::ALL.into_iter().enumerate() {
                        ui.selectable_value(&mut draft.anchor, anchor, "◼")
                            .on_hover_text(anchor.label());
                        if index % 3 == 2 {
                            ui.end_row();
                        }
                    }
                });
            ui.small(draft.anchor.label());
        })
        .response
        .on_hover_text(crate::localization::text(
            "The point of the text block that sits at the anchor position",
        ));
        ui.horizontal(|ui| {
            ui.label(crate::localization::text("Align"));
            for (alignment, label) in [
                (TextAlignment::Left, "Left"),
                (TextAlignment::Center, "Center"),
                (TextAlignment::Right, "Right"),
            ] {
                ui.selectable_value(
                    &mut draft.alignment,
                    alignment,
                    crate::localization::text(label),
                );
            }
        })
        .response
        .on_hover_text(crate::localization::text(
            "Alignment of each line inside the text block",
        ));
        crate::numeric_field::NumericField::new(crate::localization::text("Rotation"), "deg")
            .id(ui.make_persistent_id("sketch-text-rotation"))
            .help("Counterclockwise about the anchor")
            .value(ui, &mut draft.rotation_deg, -360.0..=360.0);
        if let Some(editing) = self.text_tool.editing.as_ref() {
            let id = editing.id;
            let draft = &mut self.text_tool.draft;
            for (axis, value) in ["Position X", "Position Y"]
                .into_iter()
                .zip(&mut draft.position_mm)
            {
                crate::numeric_field::NumericField::new(axis, "mm")
                    .id(ui.make_persistent_id(("sketch-text-position", axis)))
                    .help("Anchor position in sketch coordinates")
                    .value(ui, value, f64::NEG_INFINITY..=f64::INFINITY);
            }
            let changed = *draft != editing.style;
            if ui.button(text("New text")).clicked() {
                self.clear_text_edit();
                self.message = text("Click in the sketch to place new text").into();
                return;
            }
            ui.small(text("Press Delete to remove the selected text"));
            use crate::inspector_actions::{self, Button, Owner};
            let actions = inspector_actions::row(
                ui,
                Owner::Drawing,
                None,
                Button::new(
                    text("Apply changes"),
                    changed,
                    text("Update the selected text"),
                ),
                Button::new(text("Cancel edit"), true, text("Discard the text draft")),
            );
            if actions.cancel {
                self.clear_text_edit();
                self.select_tool();
            } else if actions.apply {
                let style = self.text_tool.draft.clone();
                self.message = match self.apply_text(
                    session,
                    TextOperation::Edit {
                        text: id,
                        style: style.clone(),
                    },
                ) {
                    Ok(_) => {
                        self.text_tool.editing = Some(SketchText { id, style });
                        text("Text updated · Undo restores the previous text").into()
                    }
                    Err(error) => error,
                };
            }
        }
    }
    /// One solver-checked transaction; failures change nothing.
    pub fn apply_text(
        &mut self,
        session: &mut Session,
        operation: TextOperation,
    ) -> Result<EntityId, String> {
        self.apply_text_with_channel(session, operation, Channel::Ui)
    }

    pub(super) fn apply_text_with_channel(
        &mut self,
        session: &mut Session,
        operation: TextOperation,
        channel: Channel,
    ) -> Result<EntityId, String> {
        if !self.editing || self.has_pending_edits() {
            return Err("Open a sketch and apply or discard pending edits first".into());
        }
        let id = self.selected.ok_or("Select a sketch")?;
        let prepared = multicad_solver::prepare_text(
            session,
            session.revision(),
            Actor::local(channel),
            id,
            self.evaluated.as_ref(),
            &operation,
        )
        .map_err(|e| e.to_string())?;
        let preview = prepared.edit.preview.ok_or_else(|| {
            format!(
                "The sketch does not solve with this text ({:?}); nothing changed",
                prepared.edit.evaluation.diagnostics.state
            )
        })?;
        session.commit(preview).map_err(|e| e.to_string())?;
        self.revision = session.revision();
        Ok(prepared.text)
    }
    /// Display-only outline and anchor marker of one text.
    fn paint_text(
        &self,
        painter: &egui::Painter,
        passive: &[super::viewport_panes::PaneView],
        input: &draw_modes::ModePointer,
        text: &SketchText,
        color: Color32,
    ) {
        let Ok(contours) = text.contours() else {
            return;
        };
        let stroke = Stroke::new(1., color);
        for contour in contours {
            for pair in contour.samples(4).windows(2) {
                let [a, b] = [input.frame.point(pair[0]), input.frame.point(pair[1])];
                if let Some(segment) = self.camera.segment(a, b, input.rect) {
                    painter.line_segment(segment, stroke);
                }
                for pane in passive {
                    pane.segment(a, b, stroke);
                }
            }
        }
        let world = input.frame.point(text.anchor_mm());
        let anchor = self.camera.project(world.map(|v| v as f32), input.rect);
        let stroke = Stroke::new(1.5, color);
        painter.circle_stroke(Pos2::new(anchor[0], anchor[1]), 4., stroke);
        for pane in passive {
            pane.painter.circle_stroke(pane.project(world), 4., stroke);
        }
    }
    pub(super) fn text_pointer(
        &mut self,
        painter: &egui::Painter,
        passive: &[super::viewport_panes::PaneView],
        session: &mut Session,
        input: draw_modes::ModePointer,
    ) {
        let texts = self.sketch_texts(session);
        if let Some(editing) = self
            .text_tool
            .editing
            .as_ref()
            .and_then(|selected| texts.iter().find(|text| text.id == selected.id))
        {
            self.paint_text(painter, passive, &input, editing, SELECTED);
        }
        // Selection uses the unsnapped cursor and the same screen tolerance as
        // other sketch curves. Only new placement uses the snapped point.
        let hit = self
            .camera
            .on_plane(input.screen, input.rect, input.frame)
            .and_then(|point| text_at(&texts, point))
            .or_else(|| {
                if !input.clicked {
                    return None;
                }
                texts
                    .iter()
                    .filter_map(|text| {
                        let curves: Vec<_> = text
                            .contours()
                            .ok()?
                            .into_iter()
                            .map(|contour| Geometry::BSpline {
                                id: contour.id,
                                poles: contour.poles,
                                basis: contour.basis,
                            })
                            .collect();
                        let (distance, _) = crate::sketch_selection::nearest_curve(
                            input.screen,
                            self.camera,
                            input.rect,
                            input.frame,
                            &curves,
                        )?;
                        Some((distance, text.id))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
                    .map(|(_, id)| id)
            });
        if let Some(hovered) = hit {
            if input.clicked
                && let Some(text) = texts.iter().find(|t| t.id == hovered)
            {
                self.open_text(text);
            }
            return;
        }
        if self.text_tool.editing.is_some() {
            return;
        }
        let mut style = self.text_tool.draft.clone();
        style.position_mm = input.point;
        let ghost = SketchText {
            id: self.draw_preview_id,
            style: style.clone(),
        };
        self.paint_text(painter, passive, &input, &ghost, Color32::LIGHT_YELLOW);
        if !input.clicked {
            return;
        }
        match self.apply_text(
            session,
            TextOperation::Add {
                style: style.clone(),
            },
        ) {
            Ok(id) => {
                self.open_text(&SketchText { id, style });
            }
            Err(error) => self.message = error,
        }
    }
}

//! Sketch text placement and in-place editing through the solver transaction.
use super::*;
#[path = "sketch_text_tool/fonts.rs"]
mod fonts;
use multicad_core::constraint_sketch::text::{
    SketchText, TextAlignment, TextAnchor, TextFont, TextOperation, TextPath, TextStyle,
};

/// Inspector state of the Text tool; never canonical source.
pub(super) struct TextTool {
    pub draft: TextStyle,
    /// Existing text element being edited, if any.
    pub editing: Option<SketchText>,
    pub(super) pick: Option<Pick>,
    drag: Option<Drag>,
    lookup: Option<fonts::Lookup>,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Pick {
    Replace,
    Extend,
}
struct Drag {
    at: [f64; 2],
    initial: TextStyle,
    commit: bool,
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
            pick: None,
            drag: None,
            lookup: None,
        }
    }
}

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
        self.text_tool.pick = None;
        self.text_tool.drag = None;
        if self.text_tool.editing.as_ref() != Some(text) {
            self.text_tool.draft = text.style.clone();
            self.text_tool.editing = Some(text.clone());
        }
        self.select_element(Some(shape_list::ElementKey::Text(text.id)));
        self.message = crate::localization::text("Editing selected text").into();
    }

    pub(super) fn clear_text_edit(&mut self) {
        self.text_tool.pick = None;
        self.text_tool.drag = None;
        self.text_tool.draft.path = None;
        if let Some(text) = self.text_tool.editing.take() {
            self.text_tool.draft = text.style;
            self.text_tool.draft.path = None;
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
            .or_else(|| {
                let p = point?;
                let curves = self.text_curves(session);
                texts
                    .iter()
                    .rev()
                    .find(|t| t.contains_on(p, &curves))
                    .map(|t| t.id)
            });
        let Some(text) = hit.and_then(|id| texts.into_iter().find(|t| t.id == id)) else {
            return false;
        };
        if self
            .text_tool
            .editing
            .as_ref()
            .is_some_and(|t| t.id != text.id && self.text_tool.draft != t.style)
        {
            self.message = "Apply or cancel the current text edit first".into();
            return true;
        }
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
        use crate::controls;
        controls::inspector_form_layout(ui);
        let text = crate::localization::text;
        let editing = self.text_tool.editing.as_ref();
        let geometry = self.text_curves(session);
        let draft = &mut self.text_tool.draft;
        let caption = ui.label(text("Text content"));
        let width = controls::inspector_width(ui);
        ui.add(
            egui::TextEdit::multiline(&mut draft.text)
                .id_salt("sketch-text-content")
                .font(egui::TextStyle::Heading)
                .margin(controls::INSPECTOR_TEXT_MARGIN)
                .desired_rows(3)
                .desired_width(width),
        )
        .labelled_by(caption.id)
        .on_hover_text(text(
            "Printable ASCII or ÄÖÜäöüßéèàç°±µ · Enter starts a new line",
        ));
        if let Err(message) = fonts::picker(ui, draft, &mut self.text_tool.lookup) {
            self.message = message;
        }
        let number = |ui: &mut egui::Ui,
                      id: &str,
                      label: &str,
                      value: &mut f64,
                      range: std::ops::RangeInclusive<f64>,
                      unit: &str,
                      help: &str| {
            crate::numeric_field::NumericField::new(text(label), unit)
                .id(ui.make_persistent_id(id))
                .help(help)
                .value(ui, value, range);
        };
        number(
            ui,
            "sketch-text-size",
            "Size",
            &mut draft.height_mm,
            0.1..=10000.,
            "mm",
            "Cap height of a capital H",
        );
        ui.label(text("Anchor"));
        controls::inspector_combo(ui, "sketch-text-anchor")
            .selected_text(draft.anchor.label())
            .show_ui(ui, |ui| {
                for anchor in TextAnchor::ALL {
                    ui.selectable_value(&mut draft.anchor, anchor, anchor.label());
                }
            })
            .response
            .on_hover_text(text(
                "The point of the block attached to the placement point",
            ));
        ui.label(text("Align"));
        let alignments = [
            (TextAlignment::Left, "Left"),
            (TextAlignment::Center, "Center"),
            (TextAlignment::Right, "Right"),
        ];
        let current = alignments
            .iter()
            .find(|(a, _)| *a == draft.alignment)
            .unwrap()
            .1;
        controls::inspector_combo(ui, "sketch-text-align")
            .selected_text(text(current))
            .show_ui(ui, |ui| {
                for (alignment, label) in alignments {
                    ui.selectable_value(&mut draft.alignment, alignment, text(label));
                }
            })
            .response
            .on_hover_text(text("Alignment of each line inside the text block"));
        number(
            ui,
            "sketch-text-rotation",
            "Rotation",
            &mut draft.rotation_deg,
            -360.0..=360.0,
            "deg",
            "Counterclockwise about the anchor or path tangent",
        );
        let validation = SketchText {
            id: self.draw_preview_id,
            style: draft.clone(),
        }
        .contours_on(&geometry);
        if let Err(e) = &validation {
            ui.colored_label(ui.visuals().error_fg_color, e.to_string());
        }
        let pick = &mut self.text_tool.pick;
        if let Some(path) = &mut draft.path {
            if pick.is_none() && inspector_action(ui, text("Add edge"), true).clicked() {
                *pick = Some(Pick::Extend);
            }
            number(
                ui,
                "text-station",
                "Along path",
                &mut path.along_mm,
                -1e9..=1e9,
                "mm",
                "Anchor distance from the start of the path",
            );
            number(
                ui,
                "text-normal",
                "Offset",
                &mut path.offset_mm,
                -1e9..=1e9,
                "mm",
                "Distance perpendicular to the path",
            );
            ui.checkbox(&mut path.reverse, text("Reverse"));
            if inspector_action(ui, text("Detach"), true).clicked() {
                if let Ok((anchor, _)) = path.frame(&geometry) {
                    draft.position_mm = anchor;
                }
                draft.path = None;
                *pick = None;
            }
        }
        if pick.is_some() {
            ui.small(text("Click a circle, rectangle or connected sketch edge"));
            if inspector_action(ui, text("Stop picking"), true).clicked() {
                *pick = None;
            }
        } else if inspector_action(
            ui,
            text(if draft.path.is_some() {
                "Change path"
            } else {
                "Follow path"
            }),
            true,
        )
        .clicked()
        {
            *pick = Some(Pick::Replace);
        }
        if editing.is_some() || draft.path.is_some() {
            let changed = editing.is_none_or(|t| *draft != t.style);
            ui.small(text(if changed {
                "Apply or cancel before placing another label"
            } else {
                "Drag to move · Click empty space to place another label"
            }));
            use crate::inspector_actions::{self, Button, Owner};
            let actions = inspector_actions::row(
                ui,
                Owner::Drawing,
                None,
                Button::new(
                    text("Apply changes"),
                    changed && validation.is_ok(),
                    text("Update the selected text"),
                ),
                Button::new(text("Cancel edit"), true, text("Discard the text draft")),
            );
            if actions.cancel {
                self.clear_text_edit();
                self.select_tool();
            } else if actions.apply {
                if editing.is_some() {
                    self.commit_text_edit(session);
                } else {
                    self.place_text(session, self.text_tool.draft.clone());
                }
            }
        } else if pick.is_none() {
            ui.small(text("Click in the sketch to place new text"));
        }
    }

    fn commit_text_edit(&mut self, session: &mut Session) {
        let Some(id) = self.text_tool.editing.as_ref().map(|t| t.id) else {
            return;
        };
        let style = self.text_tool.draft.clone();
        match self.apply_text(
            session,
            TextOperation::Edit {
                text: id,
                style: style.clone(),
            },
        ) {
            Ok(_) => {
                self.text_tool.editing = Some(SketchText { id, style });
                self.text_tool.pick = None;
                self.message =
                    crate::localization::text("Text updated · Undo restores the previous text")
                        .into();
            }
            Err(error) => self.message = error,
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
    fn text_curves(&self, session: &Session) -> Vec<Geometry> {
        self.selected
            .and_then(|id| {
                self.read_solved_source(session.document(), id, session.revision())
                    .ok()
            })
            .and_then(|(source, _, _)| source.sketch.curve_geometry().ok())
            .unwrap_or_default()
    }

    /// Keep solved geometry intact for selection and rebuild. Substitute
    /// the draft in this frame's display copy only, even over the inspector.
    pub(super) fn preview_text(
        &self,
        geometry: &mut Vec<Geometry>,
        highlight: &mut std::collections::BTreeSet<EntityId>,
    ) -> Option<[f64; 2]> {
        let original = self.text_tool.editing.as_ref();
        let draft = &self.text_tool.draft;
        if original.is_none() && draft.path.is_none() {
            return None;
        }
        let anchor = if let Some(path) = &draft.path {
            highlight.extend(&path.curves);
            path.frame(geometry).ok()?.0
        } else {
            draft.position_mm
        };
        if original.is_none_or(|t| *draft != t.style) {
            if let Some(original) = original {
                let ids = original.contour_ids().ok()?;
                geometry.retain(|curve| !ids.contains(&curve.id()));
            }
            let text = SketchText {
                id: original.map_or(self.draw_preview_id, |t| t.id),
                style: draft.clone(),
            };
            for contour in text.contours_on(geometry).ok()? {
                highlight.insert(contour.id);
                geometry.push(Geometry::BSpline {
                    id: contour.id,
                    poles: contour.poles,
                    basis: contour.basis,
                });
            }
        }
        Some(anchor)
    }
    pub(super) fn drag_text(
        &mut self,
        session: &mut Session,
        response: &egui::Response,
        rect: Rect,
    ) {
        if self.text_tool.pick.is_some() || self.has_pending_edits() {
            return;
        }
        let primary = egui::PointerButton::Primary;
        if self.text_tool.drag.is_none() && !response.drag_started_by(primary) {
            return;
        }
        let Some(id) = self.selected else { return };
        let Ok((source, frame, _)) = self.read_sketch(session.document(), id, session.revision())
        else {
            return;
        };
        let Some(surface) = self.surface(session, id, frame) else {
            return;
        };
        if response.drag_started_by(primary)
            && let Some(start) = response.ctx.input(|i| i.pointer.press_origin())
            && let Some(at) = surface.pick(self.camera, start, rect)
        {
            let mut geometry = source.geometry;
            let anchor = self
                .preview_text(&mut geometry, &mut Default::default())
                .is_some_and(|p| {
                    let [x, y, _] = self
                        .camera
                        .project(surface.point(p).map(|v| v as f32), rect);
                    Pos2::new(x, y).distance(start) <= 9.
                });
            let curve = crate::sketch_selection::nearest_curve(
                start,
                self.camera,
                rect,
                surface,
                &geometry,
            )
            .map(|(_, id)| id);
            if !anchor && !self.select_text_at(session, curve, Some(at)) {
                return;
            }
            let Some(original) = &self.text_tool.editing else {
                return;
            };
            let initial = self.text_tool.draft.clone();
            self.text_tool.drag = Some(Drag {
                at,
                commit: original.style == initial,
                initial,
            });
        }
        let Some(drag) = &self.text_tool.drag else {
            return;
        };
        if let Some(cursor) = response.interact_pointer_pos()
            && let Some([a, b]) = surface.pick(self.camera, cursor, rect)
        {
            let (dx, dy) = (a - drag.at[0], b - drag.at[1]);
            let mut draft = drag.initial.clone();
            if let Some(path) = &mut draft.path {
                if let Ok((_, [x, y])) = path.frame(&self.text_curves(session)) {
                    path.along_mm += dx * x + dy * y;
                    path.offset_mm += dy * x - dx * y;
                }
            } else {
                draft.position_mm[0] += dx;
                draft.position_mm[1] += dy;
            }
            self.text_tool.draft = draft;
            response.ctx.request_repaint();
        }
        if !response.ctx.input(|i| i.pointer.primary_down())
            && let Some(drag) = self.text_tool.drag.take()
        {
            if !response.drag_stopped_by(primary) {
                self.text_tool.draft = drag.initial;
            } else if drag.commit && drag.initial != self.text_tool.draft {
                self.commit_text_edit(session);
            }
        }
    }

    fn pick_text_path(
        &mut self,
        session: &mut Session,
        curve: EntityId,
        geometry: &[Geometry],
        pick: Pick,
    ) {
        let Some(source) = self
            .selected
            .and_then(|id| shape_list::canonical(session.document(), id))
        else {
            return;
        };
        let mut style = self.text_tool.draft.clone();
        let mut path = match (pick, style.path.take()) {
            (Pick::Extend, Some(mut path)) => {
                path.curves.push(curve);
                path
            }
            _ => {
                let curves = source
                    .sketch
                    .shapes
                    .iter()
                    .find(|s| s.curves.contains(&curve))
                    .map(|s| s.curves.clone())
                    .unwrap_or_else(|| vec![curve]);
                TextPath {
                    curves,
                    along_mm: 0.,
                    offset_mm: 0.,
                    reverse: false,
                }
            }
        };
        match path.length_mm(geometry) {
            Ok(length) => {
                if pick == Pick::Replace || self.text_tool.editing.is_none() {
                    path.along_mm = match style.anchor {
                        TextAnchor::TopLeft | TextAnchor::LeftCenter | TextAnchor::BottomLeft => 0.,
                        TextAnchor::TopRight
                        | TextAnchor::RightCenter
                        | TextAnchor::BottomRight => length,
                        _ => length / 2.,
                    };
                }
            }
            Err(e) => {
                self.message = e.to_string();
                return;
            }
        }
        if let Ok((position, _)) = path.frame(geometry) {
            style.position_mm = position;
        }
        style.path = Some(path);
        self.text_tool.draft = style;
        self.text_tool.pick = None;
    }
    fn place_text(&mut self, session: &mut Session, style: TextStyle) {
        match self.apply_text(
            session,
            TextOperation::Add {
                style: style.clone(),
            },
        ) {
            Ok(id) => self.open_text(&SketchText { id, style }),
            Err(error) => self.message = error,
        }
    }
    pub(super) fn text_pointer(
        &mut self,
        painter: &egui::Painter,
        passive: &[super::viewport_panes::PaneView],
        session: &mut Session,
        input: draw_modes::ModePointer,
    ) {
        if self.text_tool.drag.is_some() {
            return;
        }
        let Some(id) = self.selected else { return };
        let Some(surface) = self.surface(session, id, input.frame) else {
            return;
        };
        if let Some(pick) = self.text_tool.pick {
            let curves = self.text_curves(session);
            if input.clicked {
                if let Some((_, curve)) = crate::sketch_selection::nearest_curve(
                    input.screen,
                    self.camera,
                    input.rect,
                    surface,
                    &curves,
                ) {
                    self.pick_text_path(session, curve, &curves, pick);
                } else {
                    self.message = "Click an existing sketch curve".into();
                }
            }
            return;
        }
        if self.text_tool.editing.is_none() && self.text_tool.draft.path.is_some() {
            return;
        }
        if input.clicked {
            let Ok((source, _, _)) = self.read_sketch(session.document(), id, session.revision())
            else {
                return;
            };
            let curve = crate::sketch_selection::nearest_curve(
                input.screen,
                self.camera,
                input.rect,
                surface,
                &source.geometry,
            )
            .map(|(_, id)| id);
            if self.select_text_at(
                session,
                curve,
                surface.pick(self.camera, input.screen, input.rect),
            ) {
                return;
            }
        }
        let mut style = self.text_tool.draft.clone();
        if let Some(original) = &self.text_tool.editing
            && (!input.clicked || style != original.style)
        {
            return;
        }
        style.position_mm = input.point;
        style.path = None;
        if input.clicked {
            self.place_text(session, style);
            return;
        }
        let ghost = SketchText {
            id: self.draw_preview_id,
            style,
        };
        let Ok(contours) = ghost.contours() else {
            return;
        };
        let stroke = Stroke::new(1., Color32::LIGHT_YELLOW);
        for contour in contours {
            for pair in contour.samples(4).windows(2) {
                for [a, b] in surface.segments([pair[0], pair[1]]) {
                    if let Some(segment) = self.camera.segment(a, b, input.rect) {
                        painter.line_segment(segment, stroke);
                    }
                    for pane in passive {
                        pane.segment(a, b, stroke);
                    }
                }
            }
        }
    }
}

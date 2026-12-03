//! Wall panel layout form. The drawing and the native preview share the core plan.
use super::{
    FormStamp, PreviewState, cabinet,
    form::{self, FormAction, ModelEvent, ModelRequest},
};
use crate::{
    controls, egui, localization::text, materials::ToolStock, numeric_field::NumericField,
};
use multicad_core::{
    commands::Session,
    document::{Document, EntityId},
    materials::PanelEdgeProfile,
    model::{
        self, EditablePaneling, PanelEdgeName, PanelPlane, PanelingAttachmentRequest,
        PanelingEditId, PanelingError, PanelingInput, PanelingPiece, PanelingPlan, PanelingRequest,
        PanelingSeamSide, SavedPaneling,
    },
};
mod canvas;
mod editor;
use editor::LayoutEditor;

pub(super) const TITLE: &str = "Paneling assistant";

enum PanelingFormError {
    MalformedMeasure,
    MissingStock,
    Layout(PanelingError),
}

impl PanelingFormError {
    fn message(&self) -> String {
        match self {
            Self::MalformedMeasure => text("Enter a number in each highlighted field.").into(),
            Self::MissingStock => text("Choose the panel stock for this wall.").into(),
            Self::Layout(PanelingError::IncompatibleSeam { first, second }) => {
                let first = seam_side(*first);
                let second = seam_side(*second);
                crate::localization::localized_format!(
                    "{first} cannot join {second}.",
                    "{first} passt nicht zu {second}."
                )
            }
            Self::Layout(error) => crate::localization::feedback(error.to_string()),
        }
    }
}

struct Measure {
    value: f64,
    malformed: Option<String>,
}

impl Measure {
    fn new(value: f64) -> Self {
        Self {
            value,
            malformed: None,
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, label: &str) -> bool {
        NumericField::new(text(label), "mm")
            .draft_value(ui, &mut self.value, &mut self.malformed)
            .input
            .changed()
    }
}

pub(super) struct PanelingPanel {
    stamp: FormStamp,
    name: String,
    stock: Option<EntityId>,
    plane: PanelPlane,
    width: Measure,
    height: Measure,
    origin: [Measure; 3],
    stagger: bool,
    revision: Option<u64>,
    plan: Option<Result<PanelingPlan, PanelingFormError>>,
    selected: Option<usize>,
    editor: Option<LayoutEditor>,
    target: Option<PanelingEditId>,
    attachment: Option<PanelingAttachment>,
    two_d: bool,
    open_error: Option<String>,
}

struct PanelingAttachment {
    source: EntityId,
    id: EntityId,
    saved: bool,
    stale: bool,
    removing: bool,
}

impl PanelingPanel {
    pub(super) fn new(document: &Document, name: String) -> Self {
        Self {
            stamp: FormStamp::new(),
            name,
            stock: cabinet::panel_stocks(document).first().map(|stock| stock.0),
            plane: PanelPlane::Xz,
            width: Measure::new(1500.),
            height: Measure::new(1500.),
            origin: std::array::from_fn(|_| Measure::new(0.)),
            stagger: false,
            revision: None,
            plan: None,
            selected: None,
            editor: None,
            target: None,
            attachment: None,
            two_d: false,
            open_error: None,
        }
    }

    pub(super) fn saved(saved: SavedPaneling) -> Self {
        let mut panel = Self::for_layout(saved.name, saved.layout);
        panel.target = Some(saved.id);
        panel
    }

    pub(super) fn for_source(document: &Document, source: EntityId) -> Result<Self, String> {
        let name = document
            .get(source)
            .ok_or("The panel is missing")?
            .name
            .clone();
        let saved =
            model::attached_paneling_for(document, source).map_err(|error| error.to_string())?;
        let (id, layout, saved, stale) = if let Some(record) = saved {
            (record.id, record.layout, true, record.pieces.is_none())
        } else {
            let input = model::paneling_source_input(document, source)
                .map_err(|error| error.to_string())?;
            model::paneling_stock_cover(document, &input).map_err(|error| error.to_string())?;
            let layout = EditablePaneling::automatic(document, &input).unwrap_or_else(|_| {
                EditablePaneling {
                    input,
                    tiles: vec![],
                }
            });
            (EntityId::new(), layout, false, false)
        };
        let mut panel = Self::for_layout(name, layout);
        panel.attachment = Some(PanelingAttachment {
            source,
            id,
            saved,
            stale,
            removing: false,
        });
        if let Some(editor) = &mut panel.editor {
            editor.attached_to_panel = true;
        }
        Ok(panel)
    }

    pub(super) fn attached_source(&self) -> Option<EntityId> {
        self.attachment.as_ref().map(|attachment| attachment.source)
    }

    fn for_layout(name: String, layout: EditablePaneling) -> Self {
        let input = &layout.input;
        Self {
            stamp: FormStamp::new(),
            name,
            stock: Some(input.stock),
            plane: input.plane,
            width: Measure::new(input.width_mm),
            height: Measure::new(input.height_mm),
            origin: input.origin_mm.map(Measure::new),
            stagger: input.stagger,
            revision: None,
            plan: None,
            selected: None,
            editor: Some(LayoutEditor::new(layout)),
            target: None,
            attachment: None,
            two_d: true,
            open_error: None,
        }
    }

    pub(super) fn stamp(&self) -> FormStamp {
        self.stamp
    }

    pub(super) fn select_stock(&mut self, stock: EntityId) {
        self.stock = Some(stock);
        self.changed();
    }

    pub(super) fn has_valid_plan(&self) -> bool {
        if self.removing() {
            return true;
        }
        if let Some(editor) = &self.editor {
            return editor.can_apply();
        }
        self.plan.as_ref().is_some_and(Result::is_ok)
    }

    fn changed(&mut self) {
        self.stamp.changed();
        self.plan = None;
        self.selected = None;
        self.open_error = None;
    }

    pub(super) fn sync_source(&mut self, session: &Session) {
        if self.revision != Some(session.revision()) {
            self.revision = Some(session.revision());
            self.plan = None;
            if let Some(editor) = &mut self.editor {
                editor.invalidate();
            }
        }
    }

    fn input(&self) -> Result<PanelingInput, PanelingFormError> {
        if [&self.width, &self.height]
            .into_iter()
            .chain(&self.origin)
            .any(|measure| measure.malformed.is_some())
        {
            return Err(PanelingFormError::MalformedMeasure);
        }
        let stock = self.stock.ok_or(PanelingFormError::MissingStock)?;
        Ok(PanelingInput {
            stock,
            plane: self.plane,
            origin_mm: self.origin.each_ref().map(|axis| axis.value),
            width_mm: self.width.value,
            height_mm: self.height.value,
            stagger: self.stagger,
        })
    }

    fn plan(&self, document: &Document) -> Result<PanelingPlan, PanelingFormError> {
        model::plan_paneling_detailed(document, &self.input()?).map_err(PanelingFormError::Layout)
    }

    pub(super) fn request(
        &self,
        document: &Document,
        enabled: bool,
    ) -> Result<ModelRequest, String> {
        if !enabled {
            return Err("Native modeling is unavailable".into());
        }
        if let Some(editor) = &self.editor {
            if let Some(attachment) = &self.attachment
                && attachment.removing
            {
                return Ok(ModelRequest::PanelingAttachment(Box::new(
                    PanelingAttachmentRequest::Remove {
                        source: attachment.source,
                        id: attachment.id,
                    },
                )));
            }
            if !editor.can_apply() {
                return Err("Finish the 2D layout before previewing it".into());
            }
            if let Some(attachment) = &self.attachment {
                return Ok(ModelRequest::PanelingAttachment(Box::new(
                    PanelingAttachmentRequest::Save {
                        source: attachment.source,
                        id: attachment.id,
                        layout: editor.layout.clone(),
                    },
                )));
            }
            return PanelingRequest::edit_layout(
                document,
                &self.name,
                editor.layout.clone(),
                self.target,
            )
            .map(|request| ModelRequest::Paneling(Box::new(request)))
            .map_err(|error| error.to_string());
        }
        Ok(ModelRequest::Paneling(Box::new(PanelingRequest::new(
            self.name.clone(),
            self.plan(document).map_err(|error| error.message())?,
        ))))
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_form(ui, TITLE);
        if self.editor.is_some() {
            return self.show_editor(ui, document, enabled, preview);
        }
        controls::form_instruction(
            ui,
            "Choose your stock, enter the wall size, then check where the pieces meet.",
        );
        let stocks = cabinet::panel_stocks(document);
        ui.label(text("Panel stock"));
        let (stock_changed, create) = if stocks.is_empty() {
            controls::form_instruction(
                ui,
                "For tongue and groove, scroll to Paneling stock details when you create stock.",
            );
            (false, ToolStock::Panel.show_empty_state(ui))
        } else {
            cabinet::stock_combo(ui, "paneling-stock", &stocks, &mut self.stock, true)
        };
        if create {
            return Some(ModelEvent::CreateStock(ToolStock::Panel));
        }
        let mut changed = stock_changed;
        controls::form_section(ui, "Area to cover", None);
        changed |= self.width.show(ui, "Wall width");
        changed |= self.height.show(ui, "Wall height");
        ui.label(text("Seam arrangement"));
        changed |= ui.checkbox(&mut self.stagger, text("Split every second row")).on_hover_text(text("Start with a whole row where possible. In the next row, join two pieces at the center when two pieces can cover the width.")).changed();

        if changed {
            self.changed();
        }
        if let Ok(input) = self.input() {
            if ui.button(text("Edit 2D layout")).clicked() {
                match EditablePaneling::automatic(document, &input) {
                    Ok(layout) => {
                        self.open_editor(layout);
                        return Some(ModelEvent::Changed);
                    }
                    Err(error) => self.open_error = Some(error.to_string()),
                }
            }
            if ui.button(text("Start empty")).clicked() {
                match model::paneling_stock_cover(document, &input) {
                    Ok(_) => {
                        self.open_editor(EditablePaneling {
                            input,
                            tiles: vec![],
                        });
                        return Some(ModelEvent::Changed);
                    }
                    Err(error) => self.open_error = Some(error.to_string()),
                }
            }
        }
        if let Some(error) = &self.open_error {
            ui.colored_label(
                ui.visuals().error_fg_color,
                crate::localization::feedback(error),
            );
        }
        if self.plan.is_none() {
            self.plan = Some(self.plan(document));
        }
        let is_valid = match self.plan.as_ref().expect("layout calculated") {
            Ok(plan) => {
                controls::form_section(
                    ui,
                    "Wall layout",
                    Some(
                        "Choose a piece in the drawing to compare its cut size with the area it covers.",
                    ),
                );
                diagram(ui, plan, &mut self.selected);
                true
            }
            Err(error) => {
                if !stocks.is_empty() {
                    ui.colored_label(ui.visuals().error_fg_color, error.message());
                    if matches!(
                        error,
                        PanelingFormError::Layout(PanelingError::IncompatibleSeam { .. })
                    ) {
                        ui.label(text(
                            "Choose another stock, or cancel and edit the edge profiles in Project under Materials.",
                        ));
                    }
                }
                false
            }
        };
        let edited_placement = ui
            .collapsing(text("Placement"), |ui| {
                ui.label(text("Place the layout on"));
                let plane_name = |plane| {
                    text(match plane {
                        PanelPlane::Xz => "Vertical wall (XZ)",
                        PanelPlane::Yz => "Vertical wall (YZ)",
                        PanelPlane::Xy => "Flat surface (XY)",
                    })
                };
                let mut changed = controls::inspector_combo(ui, "paneling-plane")
                    .selected_text(plane_name(self.plane))
                    .show_ui(ui, |ui| {
                        let mut changed = false;
                        for plane in [PanelPlane::Xz, PanelPlane::Yz, PanelPlane::Xy] {
                            changed |= ui
                                .selectable_value(&mut self.plane, plane, plane_name(plane))
                                .changed();
                        }
                        changed
                    })
                    .inner
                    .unwrap_or(false);
                for (field, label) in self
                    .origin
                    .iter_mut()
                    .zip(["Origin X", "Origin Y", "Origin Z"])
                {
                    changed |= field.show(ui, label);
                }
                changed
            })
            .body_returned
            .unwrap_or(false);
        if edited_placement {
            changed = true;
            self.changed();
        }
        if is_valid {
            ui.label(text(
                "After applying, open Cut list on the Wood tab for piece sizes and edges.",
            ));
        }
        form::preview_status(ui, self.stamp, preview);
        match form::actions(
            ui,
            is_valid && !edited_placement && enabled,
            changed,
            self.stamp,
            preview,
        ) {
            Some(FormAction::Preview) => {
                self.request(document, enabled)
                    .ok()
                    .map(|request| ModelEvent::Preview {
                        stamp: self.stamp,
                        request,
                    })
            }
            Some(FormAction::Apply) => Some(ModelEvent::Apply),
            Some(FormAction::Cancel) => Some(ModelEvent::Cancel),
            None if changed => Some(ModelEvent::Changed),
            None => None,
        }
    }

    fn open_editor(&mut self, layout: EditablePaneling) {
        self.editor = Some(LayoutEditor::new(layout));
        self.two_d = true;
        self.changed();
    }

    pub(super) fn showing_2d(&self) -> bool {
        self.two_d && self.editor.is_some() && !self.removing()
    }

    fn removing(&self) -> bool {
        self.attachment
            .as_ref()
            .is_some_and(|attachment| attachment.removing)
    }

    pub(super) fn explicitly_applied(&self) -> bool {
        self.editor.is_some()
    }

    pub(super) fn canvas(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let Some(editor) = &mut self.editor else {
            return false;
        };
        let changed = editor.canvas(ui, document);
        if changed {
            self.stamp.changed();
        }
        changed
    }

    fn show_editor(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        if self.removing() {
            controls::form_instruction(
                ui,
                "Apply removes the stock layout and keeps the modeled panel.",
            );
            return self.editor_actions(ui, document, enabled, preview, false);
        }
        if let Some(attachment) = &mut self.attachment {
            if attachment.saved && ui.button(text("Remove paneling")).clicked() {
                attachment.removing = true;
                self.changed();
                return Some(ModelEvent::Changed);
            }
            if attachment.stale {
                controls::form_instruction(
                    ui,
                    "The panel size or stock changed. Check the tile layout before applying it again.",
                );
            }
        }
        let editor = self.editor.as_mut().expect("manual layout");
        if ui
            .button(text(if self.two_d {
                "Back to 3D"
            } else {
                "Edit 2D layout"
            }))
            .clicked()
        {
            self.two_d = !self.two_d;
            editor.cancel_placement();
        }
        let changed = editor.inspector(ui, document, &self.name, self.two_d);
        if changed {
            self.stamp.changed();
        }
        self.editor_actions(ui, document, enabled, preview, changed)
    }

    fn editor_actions(
        &self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
        changed: bool,
    ) -> Option<ModelEvent> {
        let is_valid = self.has_valid_plan();
        form::preview_status(ui, self.stamp, preview);
        match form::actions(ui, is_valid && enabled, changed, self.stamp, preview) {
            Some(FormAction::Preview) => {
                self.request(document, enabled)
                    .ok()
                    .map(|request| ModelEvent::Preview {
                        stamp: self.stamp,
                        request,
                    })
            }
            Some(FormAction::Apply) => Some(ModelEvent::Apply),
            Some(FormAction::Cancel) => Some(ModelEvent::Cancel),
            None if changed => Some(ModelEvent::Changed),
            None => None,
        }
    }
}

fn diagram(ui: &mut egui::Ui, plan: &PanelingPlan, selected: &mut Option<usize>) {
    let (frame, _) = ui.allocate_exact_size(
        egui::vec2(controls::inspector_width(ui), 140.),
        egui::Sense::hover(),
    );
    let inner = frame.shrink(8.);
    if inner.is_positive() {
        let scale = (f64::from(inner.width()) / plan.input.width_mm)
            .min(f64::from(inner.height()) / plan.input.height_mm);
        let dimension = |length| (length * scale) as f32;
        let wall = egui::Rect::from_center_size(
            inner.center(),
            egui::vec2(
                dimension(plan.input.width_mm),
                dimension(plan.input.height_mm),
            ),
        );
        let painter = ui.painter_at(frame);
        painter.rect_filled(frame, 4., crate::theme::PANEL);
        for (index, piece) in plan.pieces.iter().enumerate() {
            let rect = egui::Rect::from_min_max(
                egui::pos2(
                    wall.left() + dimension(piece.u_mm),
                    wall.bottom() - dimension(piece.v_mm + piece.cover_width_mm),
                ),
                egui::pos2(
                    wall.left() + dimension(piece.u_mm + piece.cover_length_mm),
                    wall.bottom() - dimension(piece.v_mm),
                ),
            );
            let response = ui.interact(
                rect,
                ui.id().with(("panel-piece", index)),
                egui::Sense::click(),
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    ui.is_enabled(),
                    piece_name(piece),
                )
            });
            if response.clicked() {
                *selected = Some(index);
            }
            let active = *selected == Some(index) || response.hovered() || response.has_focus();
            painter.rect_filled(
                rect.shrink(0.5),
                1.,
                if active {
                    egui::Color32::from_rgb(201, 168, 109)
                } else {
                    egui::Color32::from_rgb(124, 101, 69)
                },
            );
            painter.rect_stroke(
                rect,
                1.,
                egui::Stroke::new(
                    1.,
                    if active {
                        egui::Color32::WHITE
                    } else {
                        crate::theme::PANEL
                    },
                ),
                egui::StrokeKind::Inside,
            );
            if rect.width() >= 26. && rect.height() >= 17. {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("{}.{}", piece.course, piece.position),
                    egui::FontId::proportional(11.),
                    if active {
                        egui::Color32::BLACK
                    } else {
                        egui::Color32::WHITE
                    },
                );
            }
        }
    }
    ui.small(crate::localization::localized_format!(
        "{} pieces · lines show seams",
        "{} Teile · Linien zeigen die Fugen",
        plan.pieces.len()
    ));
    if let Some(piece) = plan.pieces.get(selected.unwrap_or(0)) {
        ui.strong(piece_name(piece));
        ui.label(crate::localization::localized_format!(
            "Cut size {:.1} × {:.1} mm",
            "Zuschnitt {:.1} × {:.1} mm",
            piece.cut_length_mm,
            piece.cut_width_mm
        ));
        ui.label(crate::localization::localized_format!(
            "Covers {:.1} × {:.1} mm",
            "Deckmaß {:.1} × {:.1} mm",
            piece.cover_length_mm,
            piece.cover_width_mm
        ));
        for (side, edge) in [
            PanelEdgeName::UStart,
            PanelEdgeName::UEnd,
            PanelEdgeName::VStart,
            PanelEdgeName::VEnd,
        ]
        .into_iter()
        .zip(piece.factory_edges)
        {
            ui.label(format!("{} · {}", edge_name(side), profile_name(edge)));
        }
    }
}

fn piece_name(piece: &PanelingPiece) -> String {
    piece_label(piece.course, piece.position)
}

fn piece_label(course: usize, position: usize) -> String {
    crate::localization::localized_format!(
        "Row {course}, piece {position}",
        "Reihe {course}, Teil {position}"
    )
}

fn seam_side(side: PanelingSeamSide) -> String {
    format!(
        "{} · {} ({})",
        piece_label(side.course, side.position),
        edge_name(side.edge),
        profile_name(side.profile)
    )
}

fn edge_name(side: PanelEdgeName) -> &'static str {
    text(match side {
        PanelEdgeName::UStart => "Left edge",
        PanelEdgeName::UEnd => "Right edge",
        PanelEdgeName::VStart => "Bottom edge",
        PanelEdgeName::VEnd => "Top edge",
    })
}

fn profile_name(profile: Option<PanelEdgeProfile>) -> &'static str {
    text(match profile {
        Some(PanelEdgeProfile::Square) => "Factory square",
        Some(PanelEdgeProfile::Tongue) => "Tongue",
        Some(PanelEdgeProfile::Groove) => "Groove",
        None => "Cut square",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seam_feedback_uses_the_same_localized_edges_as_the_layout() {
        let _language = crate::localization::enter(crate::localization::Language::German);
        let side = |position, edge| PanelingSeamSide {
            course: 2,
            position,
            edge,
            profile: Some(PanelEdgeProfile::Groove),
        };
        let error = PanelingFormError::Layout(PanelingError::IncompatibleSeam {
            first: side(1, PanelEdgeName::UEnd),
            second: side(2, PanelEdgeName::UStart),
        });
        assert_eq!(
            error.message(),
            "Reihe 2, Teil 1 · Rechte Kante (Nut) passt nicht zu Reihe 2, Teil 2 · Linke Kante (Nut)."
        );
    }
}

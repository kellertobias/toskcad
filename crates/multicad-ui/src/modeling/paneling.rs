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
    model::{self, PanelPlane, PanelingInput, PanelingPiece, PanelingPlan, PanelingRequest},
};

pub(super) const TITLE: &str = "Paneling assistant";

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
    plan: Option<Result<PanelingPlan, String>>,
    selected: Option<usize>,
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
        self.plan.as_ref().is_some_and(Result::is_ok)
    }

    fn changed(&mut self) {
        self.stamp.changed();
        self.plan = None;
        self.selected = None;
    }

    pub(super) fn sync_source(&mut self, session: &Session) {
        if self.revision != Some(session.revision()) {
            self.revision = Some(session.revision());
            self.plan = None;
        }
    }

    fn plan(&self, document: &Document) -> Result<PanelingPlan, String> {
        if [&self.width, &self.height]
            .into_iter()
            .chain(&self.origin)
            .any(|measure| measure.malformed.is_some())
        {
            return Err("Enter a number in each highlighted field.".into());
        }
        let stock = self.stock.ok_or("Choose the panel stock for this wall.")?;
        model::plan_paneling(
            document,
            &PanelingInput {
                stock,
                plane: self.plane,
                origin_mm: self.origin.each_ref().map(|axis| axis.value),
                width_mm: self.width.value,
                height_mm: self.height.value,
                stagger: self.stagger,
            },
        )
        .map_err(|error| error.to_string())
    }

    pub(super) fn request(
        &self,
        document: &Document,
        enabled: bool,
    ) -> Result<PanelingRequest, String> {
        if !enabled {
            return Err("Native modeling is unavailable".into());
        }
        Ok(PanelingRequest::new(
            self.name.clone(),
            self.plan(document)?,
        ))
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_form(ui, TITLE);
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
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        crate::localization::feedback(error),
                    );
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
                        request: ModelRequest::Paneling(Box::new(request)),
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
        for (side, edge) in ["Left edge", "Right edge", "Bottom edge", "Top edge"]
            .into_iter()
            .zip(piece.factory_edges)
        {
            let profile = text(match edge {
                Some(PanelEdgeProfile::Square) => "Factory square",
                Some(PanelEdgeProfile::Tongue) => "Tongue",
                Some(PanelEdgeProfile::Groove) => "Groove",
                None => "Cut square",
            });
            ui.label(format!("{} · {profile}", text(side)));
        }
    }
}

fn piece_name(piece: &PanelingPiece) -> String {
    crate::localization::localized_format!(
        "Row {}, piece {}",
        "Reihe {}, Teil {}",
        piece.course,
        piece.position
    )
}

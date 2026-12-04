//! Weld documentation forms for individual joints and the model schedule.
use super::{
    FormStamp, PreviewState,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
    weldment::WeldmentCommand,
};
use crate::{controls, egui};
use multicad_core::{
    constraint_sketch::Dimension,
    document::{Document, EntityId},
    drawings::{WeldSide, WeldSymbol},
    model::{self, WeldDefinition, WeldScheduleRow, WeldScheduleStatus, length},
};

fn named(document: &Document, ids: impl Iterator<Item = EntityId>) -> Vec<(EntityId, String)> {
    ids.map(|id| (id, document.get(id).map_or("".into(), |e| e.name.clone())))
        .collect()
}
fn combo(
    ui: &mut egui::Ui,
    id: &str,
    empty: &str,
    items: &[(EntityId, String)],
    value: &mut Option<EntityId>,
) -> bool {
    let selected = value
        .and_then(|v| items.iter().find(|(s, _)| *s == v))
        .map_or(empty.into(), |(_, n)| n.clone());
    let mut changed = false;
    controls::inspector_combo(ui, id)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (s, n) in items {
                changed |= ui.selectable_value(value, Some(*s), n).changed();
            }
        });
    changed
}
const SYMBOLS: [(WeldSymbol, &str); 7] = [
    (WeldSymbol::Fillet, "Fillet"),
    (WeldSymbol::SquareGroove, "Square groove"),
    (WeldSymbol::VGroove, "V groove"),
    (WeldSymbol::BevelGroove, "Bevel groove"),
    (WeldSymbol::Plug, "Plug"),
    (WeldSymbol::Spot, "Spot"),
    (WeldSymbol::Seam, "Seam"),
];

pub(super) struct WeldPanel {
    stamp: FormStamp,
    existing: Option<EntityId>,
    connection: Option<EntityId>,
    fixed_connection: Option<EntityId>,
    mark: String,
    symbol: WeldSymbol,
    side: WeldSide,
    size: DimensionField,
    all_around: bool,
    field: bool,
    process: String,
    notes: String,
    schedule: Option<Vec<WeldScheduleRow>>,
    error: Option<String>,
}
impl WeldPanel {
    pub fn new(document: &Document) -> Self {
        let used: Vec<String> = model::welds(document)
            .filter_map(|e| model::read_weld(document, e.id).ok())
            .map(|w| w.mark)
            .collect();
        let mark = (1..)
            .map(|i| format!("W{i}"))
            .find(|m| !used.contains(m))
            .expect("unbounded marks");
        Self {
            stamp: FormStamp::new(),
            existing: None,
            connection: model::connections(document).next().map(|e| e.id),
            fixed_connection: None,
            mark,
            symbol: WeldSymbol::Fillet,
            side: WeldSide::Arrow,
            size: DimensionField::from_dimension(&length(4.), "mm").expect("literal field"),
            all_around: false,
            field: false,
            process: String::new(),
            notes: String::new(),
            schedule: None,
            error: None,
        }
    }
    pub(super) fn for_schedule(document: &Document, rows: &[WeldScheduleRow]) -> Self {
        Self {
            schedule: Some(rows.to_vec()),
            ..Self::new(document)
        }
    }
    pub(super) fn for_connection(document: &Document, joint: EntityId) -> Result<Self, String> {
        model::read_connection(document, joint).map_err(|error| error.to_string())?;
        let mut panel = Self::new(document);
        panel.connection = Some(joint);
        panel.fixed_connection = Some(joint);
        Ok(panel)
    }
    pub(super) fn existing(document: &Document, id: EntityId) -> Result<Self, String> {
        let mut panel = Self::new(document);
        panel.open(document, id)?;
        panel.fixed_connection = panel.connection;
        Ok(panel)
    }
    fn open(&mut self, document: &Document, id: EntityId) -> Result<(), String> {
        let w = model::read_weld(document, id).map_err(|e| e.to_string())?;
        self.existing = Some(id);
        self.connection = Some(w.connection);
        self.mark = w.mark;
        self.symbol = w.symbol;
        self.side = w.side;
        self.size = DimensionField::from_dimension(w.size.as_ref().unwrap_or(&length(0.)), "mm")?;
        self.all_around = w.all_around;
        self.field = w.field;
        self.process = w.process;
        self.notes = w.notes;
        Ok(())
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub fn label(&self) -> &'static str {
        if self.schedule.is_some() {
            "Weld schedule"
        } else {
            "Weld joint"
        }
    }
    pub fn request(&self, document: &Document, enabled: bool) -> Result<WeldmentCommand, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if let Some(rows) = &self.schedule {
            if rows.is_empty() {
                return Err("Add a weld to build its schedule.".into());
            }
            return Ok(WeldmentCommand::ScheduleOrder {
                order: rows.iter().map(|row| row.weld).collect(),
            });
        }
        let connection = self
            .fixed_connection
            .or(self.connection)
            .ok_or("Choose a member connection created with Joint.")?;
        let size = self.size.resolve(document)?;
        let zero = matches!(size, Dimension::Literal { value, .. } if value == 0.);
        let saved = self
            .existing
            .map(|id| model::read_weld(document, id))
            .transpose()
            .map_err(|error| error.to_string())?;
        let frame_joint = saved.as_ref().and_then(|weld| weld.frame_joint);
        let weld = WeldDefinition {
            connection,
            mark: self.mark.trim().to_owned(),
            symbol: self.symbol,
            side: self.side,
            size: (!zero).then_some(size),
            length: saved.and_then(|weld| weld.length),
            all_around: self.all_around,
            field: self.field,
            process: self.process.trim().to_owned(),
            notes: self.notes.trim().to_owned(),
            frame_joint,
        };
        weld.validate().map_err(|e| e.to_string())?;
        Ok(WeldmentCommand::Weld {
            existing: self.existing,
            weld: Box::new(weld),
        })
    }
    fn show_weld(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let mut changed = false;
        let welds = named(
            document,
            model::welds(document).filter_map(|entity| {
                self.fixed_connection
                    .is_none_or(|joint| {
                        model::read_weld(document, entity.id)
                            .is_ok_and(|weld| weld.connection == joint)
                    })
                    .then_some(entity.id)
            }),
        );
        if !welds.is_empty() {
            let mut pick = self.existing;
            if combo(ui, "weld-existing", "New weld", &welds, &mut pick)
                && let Some(id) = pick
            {
                if let Err(e) = self.open(document, id) {
                    self.error = Some(e);
                }
                changed = true;
            }
        }
        let connections = named(document, model::connections(document).map(|e| e.id));
        if connections.is_empty() {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                "Connect two members with Joint first.",
            );
        }
        ui.label(crate::localization::text("Connection"));
        if let Some(joint) = self.fixed_connection {
            if let Some(entity) = document.get(joint) {
                ui.strong(&entity.name);
            }
        } else {
            changed |= combo(
                ui,
                "weld-connection",
                "Choose a connection",
                &connections,
                &mut self.connection,
            );
        }
        ui.label(crate::localization::text("Mark"));
        changed |= ui.text_edit_singleline(&mut self.mark).changed();
        controls::inspector_combo(ui, "weld-symbol")
            .selected_text(
                SYMBOLS
                    .iter()
                    .find(|(s, _)| *s == self.symbol)
                    .map_or("", |s| s.1),
            )
            .show_ui(ui, |ui| {
                for (s, label) in SYMBOLS {
                    changed |= ui
                        .selectable_value(&mut self.symbol, s, crate::localization::text(label))
                        .changed();
                }
            });
        ui.horizontal(|ui| {
            for (s, label) in [
                (WeldSide::Arrow, "Arrow side"),
                (WeldSide::Other, "Other side"),
                (WeldSide::Both, "Both"),
            ] {
                changed |= ui
                    .radio_value(&mut self.side, s, crate::localization::text(label))
                    .changed();
            }
        });
        changed |= self.size.show(
            ui,
            crate::localization::text("Size"),
            crate::localization::text("Authored weld size, e.g. the fillet leg; 0 for none"),
        );
        changed |= ui
            .checkbox(
                &mut self.all_around,
                crate::localization::text("All around"),
            )
            .changed();
        changed |= ui
            .checkbox(&mut self.field, crate::localization::text("Field weld"))
            .changed();
        ui.label(crate::localization::text("Process"));
        changed |= ui.text_edit_singleline(&mut self.process).changed();
        ui.label(crate::localization::text("Access and orientation notes"));
        changed |= ui.text_edit_multiline(&mut self.notes).changed();
        changed
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_layout(ui);
        crate::controls::inspector_tool_label(ui, self.label());
        let changed = if let Some(rows) = &mut self.schedule {
            show_schedule(ui, self.stamp, rows)
        } else {
            ui.small(crate::localization::text("Documentation for drawings and schedules: not a welding procedure, distortion, strength or heat-input calculation."));
            self.show_weld(ui, document)
        };
        ui.separator();
        form::preview_status(ui, self.stamp, preview);
        let validation = self.request(document, enabled);
        if let Err(error) = &validation
            && (!enabled || self.schedule.as_ref().is_none_or(|rows| !rows.is_empty()))
        {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        let action = form::actions(ui, validation.is_ok(), changed, self.stamp, preview);
        if let Some(error) = &self.error {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        if action == Some(FormAction::Cancel) {
            return Some(ModelEvent::Cancel);
        }
        if changed {
            self.stamp.changed();
            self.error = None;
            if action != Some(FormAction::Preview) {
                return Some(ModelEvent::Changed);
            }
        }
        match action {
            Some(FormAction::Preview) => match self.request(document, enabled) {
                Ok(request) => Some(ModelEvent::Preview {
                    stamp: self.stamp,
                    request: ModelRequest::Weldment(Box::new(request)),
                }),
                Err(error) => {
                    self.error = Some(error);
                    None
                }
            },
            Some(FormAction::Apply)
                if preview.ready(self.stamp) && self.request(document, enabled).is_ok() =>
            {
                Some(ModelEvent::Apply)
            }
            _ => None,
        }
    }
}

/// The drag payload belongs to one open schedule draft.
#[derive(Clone, Copy)]
struct ScheduleDrag {
    list: egui::Id,
    weld: EntityId,
}

fn show_schedule(ui: &mut egui::Ui, stamp: FormStamp, rows: &mut [WeldScheduleRow]) -> bool {
    use crate::localization::{localized_format, text};

    if rows.is_empty() {
        ui.small(localized_format!(
            "Add a weld to build its schedule.",
            "Füge eine Schweißnaht hinzu, um ihren Ablauf zu planen."
        ));
        return false;
    }
    if stamp.revision == 0
        && rows
            .iter()
            .any(|row| row.status == WeldScheduleStatus::Suggested)
    {
        ui.strong(localized_format!(
            "Suggested order",
            "Vorgeschlagener Ablauf"
        ));
    }
    ui.small(text("Drag to reorder. Click for move options."));
    let list = ui.id().with(("weld-schedule-list", stamp.tool));
    let total = rows.len();
    let mut movement = None;
    let mut marker = None;
    for (index, row) in rows.iter().enumerate() {
        let response = ui
            .push_id((list, row.weld), |ui| {
                egui::Frame::new()
                    .fill(ui.visuals().faint_bg_color)
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .corner_radius(4)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (rect, handle) = ui.allocate_exact_size(
                                egui::vec2(18., 22.),
                                egui::Sense::click_and_drag(),
                            );
                            let label = localized_format!("Reorder {}", "{} verschieben", row.mark);
                            handle.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label)
                            });
                            let tint = if handle.hovered() || handle.dragged() {
                                ui.visuals().text_color()
                            } else {
                                ui.visuals().weak_text_color()
                            };
                            for x in [-2.5, 2.5] {
                                for y in [-5., 0., 5.] {
                                    ui.painter().circle_filled(
                                        rect.center() + egui::vec2(x, y),
                                        1.2,
                                        tint,
                                    );
                                }
                            }
                            handle.dnd_set_drag_payload(ScheduleDrag {
                                list,
                                weld: row.weld,
                            });
                            egui::Popup::menu(&handle).show(|ui| {
                                if ui
                                    .add_enabled(index > 0, egui::Button::new(text("Move up")))
                                    .clicked()
                                {
                                    movement = Some((row.weld, index - 1));
                                    ui.close();
                                }
                                if ui
                                    .add_enabled(
                                        index + 1 < total,
                                        egui::Button::new(text("Move down")),
                                    )
                                    .clicked()
                                {
                                    movement = Some((row.weld, index + 2));
                                    ui.close();
                                }
                            });
                            handle
                                .on_hover_cursor(egui::CursorIcon::Grab)
                                .on_hover_text(text("Drag to reorder. Click for move options."));
                            ui.strong(format!("{}. {}", index + 1, row.mark));
                            if row.status == WeldScheduleStatus::Inserted {
                                ui.small(egui::RichText::new(text("New")).strong());
                            }
                        });
                        ui.small(&row.joint);
                        if !row.notes.is_empty() {
                            ui.label(&row.notes);
                        }
                    })
                    .response
            })
            .inner;
        if let Some(drag) = response.dnd_hover_payload::<ScheduleDrag>()
            && drag.list == list
            && drag.weld != row.weld
        {
            let rect = response.rect;
            let after = ui.input(|input| {
                input
                    .pointer
                    .interact_pos()
                    .is_some_and(|p| p.y >= rect.center().y)
            });
            marker = Some((
                rect.x_range(),
                if after { rect.bottom() } else { rect.top() },
            ));
            if response.dnd_release_payload::<ScheduleDrag>().is_some() {
                movement = Some((drag.weld, index + usize::from(after)));
            }
        }
    }
    if let Some((x_range, y)) = marker {
        ui.painter()
            .hline(x_range, y, ui.visuals().selection.stroke);
    }
    let Some((weld, insertion)) = movement else {
        return false;
    };
    let Some(from) = rows.iter().position(|row| row.weld == weld) else {
        return false;
    };
    if insertion < from {
        rows[insertion..=from].rotate_right(1);
    } else if insertion > from + 1 {
        rows[from..insertion].rotate_left(1);
    } else {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{
        commands::{Actor, Channel, Session},
        document::{Entity, EntityData},
        materials::{LibraryDefinition, ProfileShape, Stock, StockKind, prepare_library},
        model::{
            BodyOutput, ConnectionDefinition, ConnectionKind, MemberDefinition, MemberPath,
            MemberRequest, SequenceDefinition, SequenceStep,
        },
    };
    use multicad_model::Compiler;

    #[test]
    fn form_adds_a_weld_and_orders_the_sequence() {
        let actor = || Actor::local(Channel::Ui);
        let mut s = Session::new(Document::new("Weld form").unwrap()).unwrap();
        let steel = Entity::new(
            "Steel",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [120, 124, 130, 255],
                section_hatch: None,
            },
        );
        let shs = LibraryDefinition::Stock(Stock {
            material: steel.id,
            paneling: None,
            specification: StockKind::Profile {
                designation: "SHS 30".into(),
                length_mm: 6000.,
                width_mm: 30.,
                height_mm: 30.,
                wall_mm: Some(2.),
                shape: ProfileShape::Rectangular,
                section: None,
                corner_radius_mm: None,
                web_mm: None,
                standard_size: None,
                saw_kerf_mm: None,
            },
        })
        .entity(EntityId::new(), "SHS 30")
        .unwrap();
        let stock = shs.id;
        s.commit(prepare_library(&s, 0, actor(), &[steel, shs]).unwrap())
            .unwrap();
        let member = |name: &str, a: [f64; 3], b: [f64; 3]| {
            MemberRequest::new(
                name,
                MemberDefinition {
                    output: BodyOutput {
                        body: EntityId::new(),
                    },
                    stock,
                    path: MemberPath::Points {
                        start: a.map(length),
                        end: b.map(length),
                    },
                    anchor: Default::default(),
                    rotation: None,
                    extend_start: None,
                    extend_end: None,
                },
            )
        };
        let all = [
            member("A", [0., 0., 0.], [500., 0., 0.]),
            member("B", [500., 0., 0.], [500., 400., 0.]),
        ];
        let p = model::prepare_members(&s, s.revision(), actor(), &all, None).unwrap();
        s.commit(p.prepared).unwrap();
        let (corner, p) = model::prepare_connection(
            &s,
            s.revision(),
            actor(),
            "Corner",
            &ConnectionDefinition {
                trim_to_stock: false,
                kind: ConnectionKind::Miter,
                members: [all[0].body, all[1].body],
                gap: None,
            },
        )
        .unwrap();
        s.commit(p).unwrap();

        // Two welds on the same connection through the form.
        for process in ["135", "141"] {
            let mut form = WeldPanel::new(s.document());
            assert_eq!(form.connection, Some(corner));
            form.process = process.into();
            let prepared = form
                .request(s.document(), true)
                .unwrap()
                .prepare(&s, actor())
                .unwrap();
            s.commit(prepared.prepared).unwrap();
        }
        let marks: Vec<_> = model::welds(s.document())
            .map(|e| model::read_weld(s.document(), e.id).unwrap().mark)
            .collect();
        assert_eq!(marks.len(), 2);
        assert!(marks.contains(&"W1".to_owned()) && marks.contains(&"W2".to_owned()));

        let weld_id = model::welds(s.document()).next().unwrap().id;
        let mut authored = model::read_weld(s.document(), weld_id).unwrap();
        authored.length = Some(length(12.));
        let prepared =
            model::prepare_weld_edit(&s, s.revision(), actor(), weld_id, &authored).unwrap();
        s.commit(prepared).unwrap();
        let mut picked = WeldPanel::existing(s.document(), weld_id).unwrap();
        assert_eq!(picked.fixed_connection, Some(corner));
        picked.side = WeldSide::Both;
        let prepared = picked
            .request(s.document(), true)
            .unwrap()
            .prepare(&s, actor())
            .unwrap();
        s.commit(prepared.prepared).unwrap();
        authored.side = WeldSide::Both;
        assert_eq!(model::read_weld(s.document(), weld_id).unwrap(), authored);

        let mut steps: Vec<_> = model::welds(s.document())
            .map(|weld| SequenceStep {
                weld: weld.id,
                note: format!("Step for {}", weld.id),
            })
            .collect();
        let first = steps[0].weld;
        steps.swap(0, 1);
        let (_, prepared) = model::prepare_sequence(
            &s,
            s.revision(),
            actor(),
            None,
            "Weld sequence",
            &SequenceDefinition {
                steps: steps.clone(),
            },
        )
        .unwrap();
        s.commit(prepared).unwrap();
        let schedule = Compiler::default()
            .compile(s.document(), s.revision())
            .unwrap()
            .weld_schedule(s.document())
            .unwrap();
        assert_eq!(schedule[1].weld, first);
        assert_eq!(schedule[1].step, Some(2));
        assert!(schedule.iter().all(|r| r.connection == corner));

        let previous = s.document().clone();
        let sequence_id = model::sequences(&previous).next().unwrap().id;
        let retained_step = steps[1].clone();
        let prepared =
            model::prepare_weld_remove(&s, s.revision(), actor(), steps[0].weld).unwrap();
        assert_eq!(s.document(), &previous);
        s.commit(prepared).unwrap();
        assert_eq!(model::welds(s.document()).count(), 1);
        assert_eq!(
            model::read_sequence(s.document(), sequence_id)
                .unwrap()
                .steps,
            vec![retained_step.clone()]
        );
        let schedule = Compiler::default()
            .compile(s.document(), s.revision())
            .unwrap()
            .weld_schedule(s.document())
            .unwrap();
        assert_eq!(schedule.len(), 1);
        assert_eq!(schedule[0].weld, retained_step.weld);
        assert_eq!(schedule[0].step, Some(1));
        assert_eq!(schedule[0].step_note, retained_step.note);
        assert_eq!(schedule[0].connection, corner);
        s.undo(s.revision(), actor()).unwrap();
        assert_eq!(s.document(), &previous);

        // An empty mark is refused before preview.
        let mut bad = WeldPanel::new(s.document());
        bad.mark = " ".into();
        assert!(bad.request(s.document(), true).is_err());
    }
}

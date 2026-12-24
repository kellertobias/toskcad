//! Vertical equipment starts on the host floor. Lift endpoints are always
//! served. A shaft may pass through any floor without an access opening.
use super::{EquipmentPanel, number};
use crate::{
    controls, egui,
    localization::{localized_format, text},
};
use multicad_core::{
    document::{Document, EntityId},
    equipment::{self, Kind, ShaftAccess, VerticalRun},
};

type Level = (EntityId, String, f64);

impl EquipmentPanel {
    pub(super) fn vertical_controls(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        ui.small(text(
            "Section height applies at every level, including skipped levels.",
        ));
        let levels = equipment::vertical_levels(document);
        if levels.is_empty() {
            ui.small(text(
                "Create a valid level before placing vertical equipment.",
            ));
            return false;
        }
        let old_floor = self.floor;
        let mut changed = level_picker(ui, "Start level", &mut self.floor, &levels, false);
        let Some(start) = levels.iter().position(|level| Some(level.0) == self.floor) else {
            return changed;
        };
        let floor = levels[start].0;
        let mut run = self.vertical.clone().unwrap_or(VerticalRun {
            end_level: floor,
            access: None,
            skipped_levels: vec![],
            pit_depth_mm: None,
            machine_room_height_mm: None,
        });
        let higher = &levels[start + 1..];
        let mut end = Some(run.end_level).filter(|id| Some(*id) != old_floor && *id != floor);
        if changed && !higher.iter().any(|level| Some(level.0) == end) {
            end = None;
        }
        changed |= level_picker(ui, "End level", &mut end, higher, true);
        if higher.is_empty() {
            ui.small(text(
                "Choose a lower start level or add a higher level to span floors.",
            ));
        }
        run.end_level = end.unwrap_or(floor);
        let shaft = self.kind == Kind::ServiceShaft;
        if shaft {
            changed |= run.pit_depth_mm.take().is_some();
            changed |= run.machine_room_height_mm.take().is_some();
            let mut access = run.access.unwrap_or(ShaftAccess::WallDoors);
            ui.label(text("Shaft access"));
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .selectable_value(&mut access, ShaftAccess::WallDoors, text("Wall doors"))
                    .changed();
                changed |= ui
                    .selectable_value(
                        &mut access,
                        ShaftAccess::FloorHatches,
                        text("Floor hatches"),
                    )
                    .changed();
            });
            if access == ShaftAccess::FloorHatches {
                ui.small(text("Use the ladder to reach each selected floor hatch."));
            }
            run.access = Some(access);
        } else {
            changed |= run.access.take().is_some();
        }
        if let Some(last) = levels[start..]
            .iter()
            .position(|level| level.0 == run.end_level)
        {
            let span = &levels[start..=start + last];
            if changed {
                run.skipped_levels.retain(|id| {
                    (shaft || (*id != floor && *id != run.end_level))
                        && span.iter().any(|level| level.0 == *id)
                });
            }
            changed |= stops(ui, &mut run, span, self.size[2], shaft);
        }
        if !shaft {
            changed |= extension(ui, "Lift pit", "Pit depth", &mut run.pit_depth_mm, 1200.);
            changed |= extension(
                ui,
                "Machine room",
                "Machine room height",
                &mut run.machine_room_height_mm,
                2400.,
            );
        }
        if changed {
            self.vertical = (run.end_level != floor
                || !run.skipped_levels.is_empty()
                || run.access == Some(ShaftAccess::FloorHatches)
                || run.pit_depth_mm.is_some()
                || run.machine_room_height_mm.is_some())
            .then_some(run);
        }
        changed
    }
}

fn level_picker(
    ui: &mut egui::Ui,
    label: &'static str,
    value: &mut Option<EntityId>,
    levels: &[Level],
    optional: bool,
) -> bool {
    let old = *value;
    let same = text("Same level");
    let caption = ui.label(text(label));
    let selected = match old {
        None if optional => same,
        _ => levels
            .iter()
            .find(|level| Some(level.0) == old)
            .map_or_else(|| text("Choose level"), |level| level.1.as_str()),
    };
    controls::inspector_combo(ui, label)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            if optional {
                ui.selectable_value(value, None, same);
            }
            for (id, name, z) in levels {
                ui.selectable_value(value, Some(*id), name)
                    .on_hover_text(format!("{z:.1} mm"));
            }
        })
        .response
        .labelled_by(caption.id);
    old != *value
}

fn stops(
    ui: &mut egui::Ui,
    run: &mut VerticalRun,
    span: &[Level],
    height: f64,
    shaft: bool,
) -> bool {
    let count = span.len();
    let travel = span[count - 1].2 - span[0].2;
    let served = count.saturating_sub(run.skipped_levels.len());
    ui.weak(if shaft {
        localized_format!(
            "Access on {served}/{count} levels · Rise {travel:.0} mm",
            "Zugang auf {served}/{count} Geschossen · Höhe {travel:.0} mm"
        )
    } else {
        localized_format!(
            "Stops {served}/{count} · Travel {travel:.0} mm",
            "Haltestellen {served}/{count} · Fahrhöhe {travel:.0} mm"
        )
    });
    if let Some(pair) = span
        .windows(2)
        .find(|pair| pair[1].2 - pair[0].2 + 1e-6 < height)
    {
        let gap = pair[1].2 - pair[0].2;
        ui.colored_label(
            ui.visuals().error_fg_color,
            localized_format!(
                "Reduce section height to {gap:.1} mm or less between {} and {}.",
                "Abschnittshöhe zwischen {} und {} auf höchstens {gap:.1} mm verringern.",
                pair[0].1,
                pair[1].1
            ),
        );
    }
    let mut changed = false;
    if shaft || count > 2 {
        egui::ScrollArea::vertical()
            .id_salt("equipment-stops")
            .max_height(150.)
            .show(ui, |ui| {
                for (i, (id, name, z)) in span.iter().enumerate() {
                    let mut serve = !run.skipped_levels.contains(id);
                    let interior = i != 0 && i + 1 != count;
                    if ui
                        .add_enabled(
                            shaft || interior,
                            egui::Checkbox::new(&mut serve, format!("{name} · {z:.0} mm")),
                        )
                        .changed()
                    {
                        if serve {
                            run.skipped_levels.retain(|skipped| skipped != id);
                        } else {
                            run.skipped_levels.push(*id);
                        }
                        changed = true;
                    }
                }
            });
    }
    changed
}

fn extension(
    ui: &mut egui::Ui,
    label: &'static str,
    field: &'static str,
    value: &mut Option<f64>,
    initial: f64,
) -> bool {
    let mut enabled = value.is_some();
    let mut changed = ui.checkbox(&mut enabled, text(label)).changed();
    if changed {
        *value = enabled.then_some(initial);
    }
    if let Some(mm) = value {
        changed |= number(ui, field, "mm", mm, 1. ..=100_000.);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modeling::equipment::EquipmentCommand;
    use multicad_core::{
        commands::{Actor, Channel},
        model::{self, LevelDefinition, length},
    };

    struct Inspector<'a> {
        ctx: egui::Context,
        doc: &'a Document,
    }

    impl<'a> Inspector<'a> {
        fn new(doc: &'a Document) -> Self {
            let ctx = egui::Context::default();
            ctx.all_styles_mut(|style| style.animation_time = 0.);
            Self { ctx, doc }
        }
        fn frame(
            &self,
            panel: &mut EquipmentPanel,
            events: Vec<egui::Event>,
        ) -> std::collections::BTreeMap<String, egui::Pos2> {
            let out = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(320., 1280.),
                    )),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    panel.show(ui, self.doc);
                },
            );
            let fields = out
                .shapes
                .iter()
                .filter_map(|clip| match &clip.shape {
                    egui::Shape::Text(t) => {
                        Some((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5))
                    }
                    _ => None,
                })
                .collect::<std::collections::BTreeMap<_, _>>();
            out.drop_without_applying_deltas();
            fields
        }
        fn click(&self, panel: &mut EquipmentPanel, label: &str) {
            self.frame(panel, vec![]);
            let fields = self.frame(panel, vec![]);
            let pos = *fields
                .get(label)
                .unwrap_or_else(|| panic!("Missing {label} in {fields:?}"));
            for pressed in [true, false] {
                self.frame(
                    panel,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
        }
    }

    #[test]
    fn shaft_access_keeps_skipped_endpoints_across_style_and_range_changes() {
        let (session, [start, end], _, _) = crate::architecture_view::tests::building();
        let doc = session.document();
        let ui = Inspector::new(doc);
        let mut panel = EquipmentPanel::new(doc);
        panel.select(Kind::ServiceShaft);
        panel.floor = Some(start);
        panel.placing = false;
        panel.placed = true;

        ui.click(&mut panel, "Floor hatches");
        assert_eq!(
            panel.vertical.as_ref().unwrap().access,
            Some(ShaftAccess::FloorHatches)
        );
        ui.click(&mut panel, "Ground · 0 mm");
        ui.click(&mut panel, "Wall doors");
        assert_eq!(panel.vertical.as_ref().unwrap().skipped_levels, [start]);
        ui.click(&mut panel, "Same level");
        ui.click(&mut panel, "Upper");
        ui.click(&mut panel, "Upper · 3000 mm");
        ui.click(&mut panel, "Floor hatches");
        let run = panel.vertical.as_ref().unwrap();
        assert_eq!(run.skipped_levels, [start, end]);
        assert_eq!(run.access, Some(ShaftAccess::FloorHatches));

        let command = panel.request(doc).unwrap();
        let EquipmentCommand::Place(request) = &command else {
            panic!()
        };
        let preview = command
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        let restored =
            EquipmentPanel::existing(preview.prepared.document(), request.placement.record)
                .unwrap();
        assert_eq!(restored.vertical, panel.vertical);

        ui.click(&mut panel, "Upper");
        ui.click(&mut panel, "Same level");
        let run = panel.vertical.as_ref().unwrap();
        assert_eq!(run.skipped_levels, [start]);
        assert_eq!(run.access, Some(ShaftAccess::FloorHatches));
        ui.click(&mut panel, "Ground · 0 mm");
        ui.click(&mut panel, "Wall doors");
        assert!(panel.vertical.is_none());
    }

    #[test]
    fn vertical_equipment_controls_preview_and_restore_levels_and_lift_options() {
        let (mut session, [start, middle], _, _) = crate::architecture_view::tests::building();
        let actor = Actor::local(Channel::Ui);
        let (top, add) = model::prepare_level(
            &session,
            session.revision(),
            actor.clone(),
            "Penthouse",
            &LevelDefinition {
                elevation: length(5800.),
                height: length(3000.),
                slab_thickness: length(200.),
            },
        )
        .unwrap();
        session.commit(add).unwrap();
        let doc = session.document();
        let ui = Inspector::new(doc);
        for kind in [Kind::ServiceShaft, Kind::LiftHydraulic] {
            let mut panel = EquipmentPanel::new(doc);
            panel.select(kind);
            panel.floor = Some(start);
            panel.placed = true;
            panel.placing = false;
            assert!(panel.vertical.is_none());
            ui.click(&mut panel, "Same level");
            ui.click(&mut panel, "Penthouse");
            ui.click(&mut panel, "Upper · 3000 mm");
            let shaft = kind == Kind::ServiceShaft;
            let fields = ui.frame(&mut panel, vec![]);
            assert_eq!(fields.contains_key("Lift pit"), !shaft);
            assert!(fields.contains_key(if shaft {
                "Access on 2/3 levels · Rise 5800 mm"
            } else {
                "Stops 2/3 · Travel 5800 mm"
            }));
            panel.size[2] = 2900.;
            assert!(
                ui.frame(&mut panel, vec![])
                    .keys()
                    .any(|label| label.starts_with("Reduce section height to 2800.0 mm"))
            );
            panel.size[2] = 2400.;
            if !shaft {
                ui.click(&mut panel, "Lift pit");
                ui.click(&mut panel, "Machine room");
                ui.click(&mut panel, "Front and rear");
            }
            let expected = Some(VerticalRun {
                end_level: top,
                access: shaft.then_some(ShaftAccess::WallDoors),
                skipped_levels: vec![middle],
                pit_depth_mm: (!shaft).then_some(1200.),
                machine_room_height_mm: (!shaft).then_some(2400.),
            });
            assert_eq!(panel.vertical, expected);
            let command = panel.request(doc).unwrap();
            let EquipmentCommand::Place(request) = &command else {
                panic!()
            };
            let preview = command.prepare(&session, actor.clone()).unwrap();
            let candidate = preview.prepared.document();
            let edit = EquipmentPanel::existing(candidate, request.placement.record).unwrap();
            let EquipmentCommand::Edit(next) = edit.request(candidate).unwrap() else {
                panic!()
            };
            assert_eq!(next.settings.vertical, expected);
            assert_eq!(next.attachment.floor, start);
        }
    }
}

//! A quote names manufacturing parts. Repeated placements share one source file.
use super::*;
use multicad_core::{document::Document, model};

pub(super) struct Sheet {
    id: EntityId,
    label: String,
    available: bool,
}

fn sheets(document: &Document) -> Vec<Sheet> {
    let mut rows: Vec<_> = document
        .entities()
        .filter_map(|part| {
            let feature = model::sheet_feature(document, part.id)?;
            let gauge = model::read_sheet(document, feature)
                .and_then(|sheet| model::read_sheet_stock(document, sheet.stock))
                .ok()
                .and_then(|stock| model::sheet_stock_values(&stock));
            Some(Sheet {
                id: part.id,
                label: match gauge {
                    Some((mm, ..)) => format!("{} · {mm} mm", part.name),
                    None => part.name.clone(),
                },
                available: gauge.is_some()
                    && model::sheet_profile_head(document, part.id).is_some(),
            })
        })
        .collect();
    rows.sort_by(|a, b| a.label.cmp(&b.label).then(a.id.cmp(&b.id)));
    for group in rows.chunk_by_mut(|a, b| a.label == b.label) {
        if group.len() > 1 {
            for (index, sheet) in group.iter_mut().enumerate() {
                sheet.label = format!("{} · {}", index + 1, sheet.label);
            }
        }
    }
    rows
}

fn active_ids(choices: &[Sheet]) -> Vec<EntityId> {
    choices
        .iter()
        .filter(|sheet| sheet.available)
        .map(|sheet| sheet.id)
        .collect()
}

impl Draft {
    pub fn sheet_step(s: &Session, captured: &[EntityId]) -> Result<Self, String> {
        let document = s.document();
        let choices = sheets(document);
        let captured = Scope {
            root: ScopeRoot::Explicit {
                entities: captured
                    .iter()
                    .copied()
                    .filter(|id| document.get(*id).is_some())
                    .collect(),
            },
            tags: None,
        };
        let selected: BTreeSet<_> = resolve_parts(document, &captured)
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|part| part.reference.part)
            .collect();
        let mut entities = active_ids(&choices);
        if entities.is_empty() {
            return Err(text("Create an active sheet metal part before exporting.").into());
        }
        if entities.iter().any(|id| selected.contains(id)) {
            entities.retain(|id| selected.contains(id));
        }
        let mut draft = Self::named(s, text("Sheet metal STEP"));
        draft.source.scope.root = ScopeRoot::Explicit { entities };
        draft.source.recipes = vec![Recipe {
            id: EntityId::new(),
            name: RecipeOutput::SheetStep.format_label().into(),
            output: RecipeOutput::SheetStep,
        }];
        Ok(draft)
    }

    pub(super) fn show_sheet_step(&mut self, ui: &mut egui::Ui, s: &Session, catalog: &Catalog) {
        let ScopeRoot::Explicit { entities } = &mut self.source.scope.root else {
            return;
        };
        let document = s.document();
        let choices = catalog.sheets.get_or_init(|| sheets(document));
        ui.horizontal_wrapped(|ui| {
            ui.strong(text("Sheet metal parts"));
            if ui.button(text("All")).clicked() {
                *entities = active_ids(choices);
            }
            if ui.button(text("None")).clicked() {
                entities.clear();
            }
        });
        entities.retain(|id| {
            if model::sheet_feature(document, *id).is_some() {
                return true;
            }
            let name = document
                .get(*id)
                .map_or_else(|| id.to_string(), |entity| entity.name.clone());
            let mut selected = true;
            ui.checkbox(&mut selected, format!("{} · {name}", text("Missing part")));
            selected
        });
        egui::ScrollArea::vertical()
            .id_salt("sheet-step-parts")
            .max_height(180.)
            .show_rows(
                ui,
                ui.spacing().interact_size.y,
                choices.len(),
                |ui, rows| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    for sheet in &choices[rows] {
                        ui.push_id(sheet.id, |ui| {
                            let mut selected = entities.contains(&sheet.id);
                            let mut label = sheet.label.clone();
                            if !sheet.available {
                                label = format!("{} · {label}", text("No active sheet"));
                            }
                            if ui
                                .add_enabled(
                                    sheet.available || selected,
                                    egui::Checkbox::new(&mut selected, label.as_str()),
                                )
                                .on_hover_text(format!("{label}\n{}", sheet.id))
                                .changed()
                            {
                                if selected {
                                    entities.push(sheet.id);
                                } else {
                                    entities.retain(|id| *id != sheet.id);
                                }
                            }
                        });
                    }
                },
            );
        if entities.is_empty() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                text("Select at least one sheet metal part."),
            );
        } else {
            ui.small(format!("{} · {}", text("Selected"), entities.len()));
        }
        ui.small(text("Each part gets a folded STEP file in millimeters. Copies and separate fasteners are excluded."));
        ui.small(text("JLCPCB accepts up to 20 drawings per upload. For assemblies, submit a combined model. Include a matching 2D drawing for technical requirements."));
        ui.hyperlink_to(
            text("JLCPCB sheet metal guide"),
            "https://jlccnc.com/help/article/sheet-metal-fabrication-guidelines",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{
        commands::{Actor, Channel},
        project_file,
    };

    #[test]
    fn no_sheet_never_creates_a_whole_project_export() {
        let session = Session::new(Document::new("Empty").unwrap()).unwrap();
        assert!(Draft::sheet_step(&session, &[]).is_err());
    }

    #[test]
    fn captured_occurrences_choose_only_the_source_sheet_and_checkboxes_edit_the_set() {
        let document = project_file::read(
            &mut include_bytes!("../../../../../examples/front-panel.tcd").as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project
        .document;
        let id = |name| document.entities().find(|e| e.name == name).unwrap().id;
        let front = id("Front panel sheet");
        let copy = id("Sheet-metal front panel");
        let other = id("Left end part");
        let mut sheet =
            model::read_sheet(&document, model::sheet_feature(&document, front).unwrap()).unwrap();
        sheet.fasteners.clear();
        let request = model::SheetRequest::new("Rear panel", sheet);
        let actor = Actor::local(Channel::Ui);
        let mut session = Session::new(document).unwrap();
        let add =
            model::prepare_sheet(&session, session.revision(), actor.clone(), &request).unwrap();
        session.commit(add.prepared).unwrap();
        let mut draft = Draft::sheet_step(&session, &[copy, other, copy]).unwrap();
        assert!(draft.source.is_sheet_step());
        assert_eq!(
            draft.source.scope.root,
            ScopeRoot::Explicit {
                entities: vec![front]
            }
        );
        let all = Draft::sheet_step(&session, &[]).unwrap();
        assert_eq!(
            all.source.scope.root,
            ScopeRoot::Explicit {
                entities: vec![front, request.body]
            }
        );

        let ctx = egui::Context::default();
        let catalog = Catalog::new(&session);
        let mut frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(300.);
                    draft.show(ui, &session, &[], &catalog, None);
                },
            )
        };
        frame(vec![]).drop_without_applying_deltas();
        let out = frame(vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Rear panel · 1.5 mm" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("second sheet checkbox with stock thickness");
        out.drop_without_applying_deltas();
        for pressed in [true, false] {
            frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ])
            .drop_without_applying_deltas();
        }
        assert_eq!(draft.source.scope.root, all.source.scope.root);
        let commit = prepare_set(
            &session,
            session.revision(),
            actor,
            draft.id,
            &draft.name,
            &draft.source,
        )
        .unwrap();
        session.commit(commit).unwrap();
        assert_eq!(
            Draft::load(&session, draft.id).unwrap().source,
            draft.source
        );
        assert_ne!(Draft::sheet_step(&session, &[]).unwrap().name, draft.name);
    }
}

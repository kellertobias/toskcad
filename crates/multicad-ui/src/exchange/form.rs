use crate::{controls, egui, localization::text, numeric_field::NumericField};
use multicad_core::{
    commands::Session,
    document::{EntityData, EntityId, Link},
    drawings,
    exchange::*,
    materials::TagQuery,
    schedules::{ScheduleKind, ScheduleSpec},
};
use std::collections::BTreeSet;
mod sheet_step;

pub(super) struct Choice {
    pub id: EntityId,
    pub name: String,
    pub copy: bool,
}
pub(super) struct PageChoice {
    pub reference: PageRef,
    pub book_name: String,
    pub number: String,
    pub title: String,
}
#[derive(Default)]
pub(super) struct Catalog {
    sheets: std::cell::OnceCell<Vec<sheet_step::Sheet>>,
    pub sources: Vec<Choice>,
    pub assemblies: Vec<Choice>,
    pub submodels: Vec<Choice>,
    pub pages: Vec<PageChoice>,
    pub errors: Vec<String>,
}
impl Catalog {
    pub fn new(s: &Session) -> Self {
        let mut value = Self::default();
        for e in s.document().entities() {
            match e.data {
                EntityData::Part { .. } | EntityData::Instance { .. } => {
                    value.sources.push(Choice {
                        id: e.id,
                        name: e.name.clone(),
                        copy: matches!(e.data, EntityData::Instance { .. }),
                    })
                }
                EntityData::Assembly { .. } => value.assemblies.push(Choice {
                    id: e.id,
                    name: e.name.clone(),
                    copy: false,
                }),
                _ if multicad_core::model::is_submodel(e) => value.submodels.push(Choice {
                    id: e.id,
                    name: if matches!(e.data, EntityData::Extension { .. }) {
                        format!("{} · {}", text("Level"), e.name)
                    } else {
                        e.name.clone()
                    },
                    copy: false,
                }),
                _ => {}
            }
        }
        value
            .submodels
            .sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        for book in drawings::books(s.document()) {
            match drawings::read(s.document(), book) {
                Ok(source) => {
                    for page in source.pages {
                        value.pages.push(PageChoice {
                            reference: PageRef {
                                book,
                                page: page.id,
                            },
                            book_name: s.document().get(book).expect("known book").name.clone(),
                            number: page.number,
                            title: page.info.title,
                        });
                    }
                }
                Err(error) => value.errors.push(error.to_string()),
            }
        }
        value
    }
}
#[derive(Clone, PartialEq)]
pub(super) struct Draft {
    pub id: EntityId,
    pub name: String,
    pub source: SetDefinition,
    pub document: EntityId,
    pub session: multicad_core::commands::SessionStamp,
    pub revision: u64,
    pub all: String,
    pub any: String,
    pub none: String,
    pub geometry: Vec<Link>,
}
impl Draft {
    pub fn new(s: &Session) -> Self {
        Self::named(s, "Model export")
    }

    fn named(s: &Session, title: &str) -> Self {
        let names: BTreeSet<_> = sets(s.document())
            .filter_map(|id| s.document().get(id).map(|entity| entity.name.as_str()))
            .collect();
        let name = (1..=names.len() + 1)
            .map(|index| {
                if index == 1 {
                    title.to_owned()
                } else {
                    format!("{title} {index}")
                }
            })
            .find(|name| !names.contains(name.as_str()))
            .expect("one candidate name per existing name plus one");
        Self {
            id: EntityId::new(),
            name,
            source: Default::default(),
            document: s.document().id(),
            session: s.stamp(),
            revision: s.revision(),
            all: String::new(),
            any: String::new(),
            none: String::new(),
            geometry: vec![],
        }
    }
    pub fn load(s: &Session, id: EntityId) -> Result<Self, String> {
        let source = read(s.document(), id).map_err(|e| e.to_string())?;
        let text = |tags: &BTreeSet<String>| tags.iter().cloned().collect::<Vec<_>>().join("\n");
        let (all, any, none) = source
            .scope
            .tags
            .as_ref()
            .map(|q| (text(&q.all), text(&q.any), text(&q.none)))
            .unwrap_or_default();
        Ok(Self {
            id,
            name: s
                .document()
                .get(id)
                .ok_or("Export set missing")?
                .name
                .clone(),
            source,
            document: s.document().id(),
            session: s.stamp(),
            revision: s.revision(),
            all,
            any,
            none,
            geometry: geometry_links(s.document(), id),
        })
    }
    pub fn sync_query(&mut self) {
        self.source.planar_faces.retain(|f| {
            self.source
                .recipes
                .iter()
                .any(|r| r.id == f.recipe && matches!(r.output, RecipeOutput::PlanarDxf { .. }))
        });
        self.geometry.retain(|l| {
            l.geometry
                .as_ref()
                .is_some_and(|g| self.source.planar_faces.iter().any(|f| f.reference == g.id))
        });
        if self.source.scope.tags.is_some() {
            let parse = |s: &str| {
                s.lines()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
                    .collect()
            };
            self.source.scope.tags = Some(TagQuery {
                all: parse(&self.all),
                any: parse(&self.any),
                none: parse(&self.none),
            });
        }
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        s: &Session,
        captured: &[EntityId],
        catalog: &Catalog,
        planar: Option<&PlanarCatalog>,
    ) -> bool {
        let mut request_planar = false;
        let caption = ui.label(crate::localization::text("Export name"));
        ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(ui.available_width()))
            .labelled_by(caption.id)
            .on_hover_text(crate::localization::text(
                "Saved name; the set's stable identity is independent of its display name",
            ));
        ui.separator();
        if self.source.is_sheet_step() {
            self.show_sheet_step(ui, s, catalog);
            self.show_naming(ui);
            return false;
        }
        ui.strong(crate::localization::text("Part scope"));
        let mut mode = match &self.source.scope.root {
            ScopeRoot::Project => 0,
            ScopeRoot::Assembly { .. } => 1,
            ScopeRoot::Explicit { entities }
                if entities.len() == 1 && catalog.submodels.iter().any(|e| e.id == entities[0]) =>
            {
                3
            }
            ScopeRoot::Explicit { .. } => 2,
        };
        let old = mode;
        let scopes = [
            "Whole project",
            "Assembly",
            "Explicit parts and copies",
            "Group or level",
        ];
        egui::ComboBox::from_id_salt("export-scope")
            .selected_text(crate::localization::text(scopes[mode]))
            .show_ui(ui, |ui| {
                for (i, label) in scopes.into_iter().enumerate() {
                    ui.add_enabled_ui(i != 3 || !catalog.submodels.is_empty(), |ui| {
                        ui.selectable_value(&mut mode, i, crate::localization::text(label));
                    });
                }
            });
        if mode != old {
            self.source.scope.root = match mode {
                0 => ScopeRoot::Project,
                1 => ScopeRoot::Assembly {
                    assembly: catalog.assemblies.first().map_or_else(
                        || {
                            EntityId::parse("00000000-0000-0000-0000-000000000000")
                                .expect("nil UUID")
                        },
                        |e| e.id,
                    ),
                },
                3 => ScopeRoot::Explicit {
                    entities: vec![
                        captured
                            .first()
                            .copied()
                            .filter(|id| catalog.submodels.iter().any(|e| e.id == *id))
                            .unwrap_or(catalog.submodels[0].id),
                    ],
                },
                _ => ScopeRoot::Explicit {
                    entities: captured.to_vec(),
                },
            };
        }
        match &mut self.source.scope.root {
            ScopeRoot::Assembly { assembly } => {
                let label = s
                    .document()
                    .get(*assembly)
                    .map_or("Choose an assembly", |e| e.name.as_str());
                egui::ComboBox::from_id_salt("export-assembly")
                    .selected_text(label)
                    .truncate()
                    .show_ui(ui, |ui| {
                        for e in &catalog.assemblies {
                            ui.selectable_value(assembly, e.id, &e.name);
                        }
                    });
            }
            ScopeRoot::Explicit { entities } if mode == 3 => {
                let id = &mut entities[0];
                let label = catalog
                    .submodels
                    .iter()
                    .find(|e| e.id == *id)
                    .map_or("", |e| e.name.as_str());
                egui::ComboBox::from_id_salt("export-submodel")
                    .selected_text(label)
                    .truncate()
                    .show_ui(ui, |ui| {
                        for e in &catalog.submodels {
                            ui.push_id(e.id, |ui| {
                                ui.selectable_value(id, e.id, &e.name);
                            });
                        }
                    });
            }
            ScopeRoot::Explicit { entities } => {
                if ui.button(crate::localization::text("Use captured model selection")).on_hover_text(crate::localization::text("Use the Part and occurrence identities captured when entering Export; visibility is ignored")).clicked(){*entities=captured.to_vec();}
                egui::ScrollArea::vertical()
                    .id_salt("export-explicit-sources")
                    .max_height(130.)
                    .show_rows(
                        ui,
                        ui.spacing().interact_size.y,
                        catalog.sources.len(),
                        |ui, rows| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                            for e in &catalog.sources[rows] {
                                let mut selected = entities.contains(&e.id);
                                let label = if e.copy {
                                    format!("{} (copy)", e.name)
                                } else {
                                    e.name.clone()
                                };
                                if ui.checkbox(&mut selected, label).changed() {
                                    if selected {
                                        entities.push(e.id);
                                    } else {
                                        entities.retain(|id| *id != e.id);
                                    }
                                }
                            }
                        },
                    );
            }
            _ => {}
        }
        let mut query = self.source.scope.tags.is_some();
        if ui.checkbox(&mut query,crate::localization::text("Filter by part tags")).on_hover_text(crate::localization::text("Intersect this scope with exact case-sensitive tags; every copy uses its source Part's tags")).changed(){self.source.scope.tags=if query{Some(TagQuery::default())}else{None};}
        if query {
            ui.small(crate::localization::text(
                "One tag per line. All, Any and Exclude combine.",
            ));
            for (label, text) in [
                ("All tags", &mut self.all),
                ("Any tag", &mut self.any),
                ("Exclude tags", &mut self.none),
            ] {
                ui.label(label);
                ui.add(
                    egui::TextEdit::multiline(text)
                        .desired_rows(2)
                        .desired_width(ui.available_width()),
                );
            }
            self.sync_query();
        }
        ui.collapsing("Drawing pages", |ui| {
            let mut mode = match self.source.pages {
                Pages::None => 0,
                Pages::Project => 1,
                Pages::Selected { .. } => 2,
            };
            let old = mode;
            egui::ComboBox::from_id_salt("export-pages")
                .selected_text(["No pages", "All current pages", "Explicit pages"][mode])
                .show_ui(ui, |ui| {
                    for (i, label) in ["No pages", "All current pages", "Explicit pages"]
                        .into_iter()
                        .enumerate()
                    {
                        ui.selectable_value(&mut mode, i, label);
                    }
                });
            if mode != old {
                self.source.pages = match mode {
                    0 => Pages::None,
                    1 => Pages::Project,
                    _ => Pages::Selected { pages: vec![] },
                };
            }
            if let Pages::Selected { pages } = &mut self.source.pages {
                if ui
                    .button(crate::localization::text("Clear selected pages"))
                    .on_hover_text(crate::localization::text(
                        "Remove the explicit page selection, then choose current pages",
                    ))
                    .clicked()
                {
                    pages.clear();
                }
                for page in &catalog.pages {
                    let mut selected = pages.contains(&page.reference);
                    if ui
                        .checkbox(
                            &mut selected,
                            format!("{} / {} · {}", page.book_name, page.number, page.title),
                        )
                        .changed()
                    {
                        if selected {
                            pages.push(page.reference.clone());
                        } else {
                            pages.retain(|p| *p != page.reference);
                        }
                    }
                }
                ui.small(crate::localization::text(
                    "Explicit pages keep selection order; Preview lists their exact output order.",
                ));
            }
            for error in &catalog.errors {
                ui.colored_label(
                    egui::Color32::LIGHT_RED,
                    crate::localization::feedback(error),
                );
            }
        });
        controls::form_section(ui, "Output recipes", None);
        let added = if ui
            .add_enabled(
                self.source.recipes.len() < 16,
                egui::Button::new(text("Add recipe")),
            )
            .clicked()
        {
            let recipe = Recipe::step("STEP");
            let id = recipe.id;
            self.source.recipes.push(recipe);
            Some(id)
        } else {
            None
        };
        if self
            .source
            .recipes
            .iter()
            .any(|r| matches!(r.output, RecipeOutput::PlanarDxf { .. }))
        {
            request_planar=ui.button(crate::localization::text("Load current planar faces")).on_hover_text(crate::localization::text("Inspect real source-bound planar faces on the native worker. Selection remains explicit for each Part occurrence")).clicked();
        }
        let fresh_planar = planar.filter(|p| {
            p.stamp.document == s.document().id()
                && p.stamp.revision == s.revision()
                && p.scope == self.source.scope
        });
        let bindings = &mut self.source.planar_faces;
        let geometry = &mut self.geometry;
        let mut remove = None;
        let headings: Vec<_> = self
            .source
            .recipes
            .iter()
            .map(|recipe| {
                if recipe.name.trim().is_empty() {
                    text(recipe.output.format_label()).into()
                } else {
                    super::recipe_title(recipe)
                }
            })
            .collect();
        let single = headings.len() == 1;
        for (index, recipe) in self.source.recipes.iter_mut().enumerate() {
            let heading = &headings[index];
            let title = if headings.iter().filter(|other| *other == heading).count() > 1 {
                format!("{} · {heading}", index + 1)
            } else {
                heading.clone()
            };
            ui.push_id(recipe.id, |ui| {
                let id = recipe.id;
                let mut edit = |ui: &mut egui::Ui| {
                    recipe_text(ui, "Recipe name", &mut recipe.name);
                    let remove_text = crate::localization::localized_format!(
                        "Remove recipe · {title}",
                        "Rezept entfernen · {title}"
                    );
                    if ui.small_button(remove_text).clicked() {
                        remove = Some(index);
                    }
                    output_controls(ui, &mut recipe.name, &mut recipe.output);
                    if matches!(recipe.output, RecipeOutput::PlanarDxf { .. }) {
                        planar_controls(ui, id, bindings, geometry, fresh_planar);
                    }
                };
                if single {
                    let header = ui.strong(&title);
                    if added == Some(id) {
                        header.scroll_to_me_animation(
                            Some(egui::Align::Center),
                            egui::style::ScrollAnimation::none(),
                        );
                    }
                    edit(ui);
                } else {
                    let added = added == Some(id);
                    let disclosure =
                        controls::inspector_collapsing_open(ui, "recipe", &title, added, edit);
                    if added {
                        disclosure.header_response.scroll_to_me_animation(
                            Some(egui::Align::Center),
                            egui::style::ScrollAnimation::none(),
                        );
                    }
                }
            });
        }
        if let Some(i) = remove {
            self.source.recipes.remove(i);
        }
        self.show_naming(ui);
        self.sync_query();
        request_planar
    }

    fn show_naming(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.collapsing(text("File naming and revision"), |ui| {
            ui.label(crate::localization::text("Filename template"));
            ui.add(
                egui::TextEdit::singleline(&mut self.source.naming.template)
                    .desired_width(ui.available_width()),
            );
            ui.small(crate::localization::text(
                "{project}, {set}, {part}, {id}, {occurrence}, {recipe}, {revision}, {page}",
            ));
            ui.small(naming_help(&self.source.naming.template));
            if ui
                .add_enabled(
                    self.source.naming.template != DEFAULT_NAMING_TEMPLATE,
                    egui::Button::new(crate::localization::text("Use readable names")),
                )
                .on_hover_text(crate::localization::localized_format!(
                    "Set the template to {DEFAULT_NAMING_TEMPLATE}",
                    "Vorlage auf {DEFAULT_NAMING_TEMPLATE} setzen"
                ))
                .clicked()
            {
                self.source.naming.template = DEFAULT_NAMING_TEMPLATE.into();
            }
            let mut custom = matches!(self.source.naming.revision, RevisionRule::Label(_));
            if ui
                .checkbox(
                    &mut custom,
                    crate::localization::text("Use an authored revision label"),
                )
                .changed()
            {
                self.source.naming.revision = if custom {
                    RevisionRule::Label("A".into())
                } else {
                    RevisionRule::ContentHash
                };
            }
            if let RevisionRule::Label(label) = &mut self.source.naming.revision {
                ui.text_edit_singleline(label);
            } else {
                ui.small(crate::localization::text(
                    "Content-hash revision stays stable when the identical source is reopened.",
                ));
            }
            ui.small(crate::localization::text(
                "Preview lists the exact resolved filenames before Run.",
            ));
        });
    }
}
fn recipe_text(ui: &mut egui::Ui, label: &str, value: &mut String) {
    let id = ui.make_persistent_id(label);
    let caption = ui.label(text(label));
    ui.add(
        egui::TextEdit::singleline(value)
            .id(id)
            .desired_width(controls::inspector_width(ui))
            .min_size(egui::vec2(0., ui.spacing().interact_size.y)),
    )
    .labelled_by(caption.id);
}

fn number(ui: &mut egui::Ui, label: &str, v: &mut f64, unit: &str) {
    NumericField::new(text(label), unit)
        .id(ui.make_persistent_id(label))
        .value(ui, v, f64::MIN..=f64::MAX);
}
fn planar_controls(
    ui: &mut egui::Ui,
    recipe: EntityId,
    bindings: &mut Vec<PlanarFace>,
    geometry: &mut Vec<Link>,
    catalog: Option<&PlanarCatalog>,
) {
    ui.small(crate::localization::text("1:1 selected-face contours. World origin is projected onto the chosen face; the horizontal world axis is explicit. Internal contours do not imply machining depth."));
    let Some(catalog) = catalog else {
        ui.colored_label(
            egui::Color32::LIGHT_YELLOW,
            "Load current planar faces for this scope before selecting or changing a face",
        );
        return;
    };
    for part in &catalog.parts {
        ui.push_id((part.subject.part, &part.subject.occurrence_path), |ui| {
            ui.strong(&part.name);
            if !part.subject.occurrence_path.is_empty() {
                ui.small(crate::localization::text(
                    "Placed occurrence · world geometry",
                ));
            }
            for message in &part.diagnostics {
                ui.colored_label(
                    egui::Color32::LIGHT_YELLOW,
                    crate::localization::feedback(message),
                );
            }
            let binding = bindings
                .iter()
                .find(|f| f.recipe == recipe && f.subject == part.subject);
            let intent = binding.and_then(|b| {
                geometry
                    .iter()
                    .find_map(|l| l.geometry.as_ref().filter(|g| g.id == b.reference))
            });
            let mut selected = intent.and_then(|g| {
                let mut matches = part.faces.iter().enumerate().filter(|(_, f)| {
                    g.origins.is_subset(&f.intent.origins)
                        && g.boundary.as_ref().is_none_or(|b| *b == f.boundary)
                });
                let first = matches.next().map(|(i, _)| i);
                if matches.next().is_none() {
                    first
                } else {
                    None
                }
            });
            let before = selected;
            crate::controls::inspector_combo(ui, "planar-face")
                .selected_text(selected.and_then(|i| part.faces.get(i)).map_or(
                    if binding.is_some() {
                        "Saved face requires repair or refreshed catalog"
                    } else {
                        "Choose a planar face…"
                    },
                    |f| f.label.as_str(),
                ))
                .show_ui(ui, |ui| {
                    for (i, face) in part.faces.iter().enumerate() {
                        ui.selectable_value(&mut selected, Some(i), &face.label);
                    }
                });
            if selected != before
                && let Some(face) = selected.and_then(|i| part.faces.get(i))
            {
                let mut intent = face.intent.clone();
                intent.id = EntityId::new();
                let old = bindings
                    .iter()
                    .find(|b| b.recipe == recipe && b.subject == part.subject)
                    .map(|b| b.reference);
                bindings.retain(|b| b.recipe != recipe || b.subject != part.subject);
                geometry.retain(|l| l.geometry.as_ref().is_none_or(|g| Some(g.id) != old));
                bindings.push(PlanarFace {
                    recipe,
                    subject: part.subject.clone(),
                    source: face.source,
                    reference: intent.id,
                    horizontal: PlanarAxis::WorldX,
                });
                geometry.push(Link {
                    target: face.source,
                    role: PLANAR_FACE_ROLE.into(),
                    geometry: Some(intent),
                });
            }
            if let Some(binding) = bindings
                .iter_mut()
                .find(|f| f.recipe == recipe && f.subject == part.subject)
            {
                ui.label(crate::localization::text(
                    "Horizontal axis projected into face",
                ));
                crate::controls::inspector_combo(ui, "planar-axis")
                    .selected_text(crate::localization::feedback(format!(
                        "{:?}",
                        binding.horizontal
                    )))
                    .show_ui(ui, |ui| {
                        for axis in [PlanarAxis::WorldX, PlanarAxis::WorldY, PlanarAxis::WorldZ] {
                            ui.selectable_value(
                                &mut binding.horizontal,
                                axis,
                                crate::localization::feedback(format!("{axis:?}")),
                            );
                        }
                    });
                if let Some(face) = selected.and_then(|i| part.faces.get(i))
                    && let Err(error) = binding.horizontal.frame(face.plane)
                {
                    ui.colored_label(
                        egui::Color32::LIGHT_RED,
                        crate::localization::feedback(error),
                    );
                }
            }
        });
    }
}
fn output_controls(ui: &mut egui::Ui, name: &mut String, output: &mut RecipeOutput) {
    let formats = [
        "STEP",
        "OBJ",
        "STL",
        "3MF",
        "GLB",
        "Planar DXF",
        "Drawing DXF",
        "Multi-page PDF",
        "Schedule CSV",
    ];
    let mut kind = match output {
        RecipeOutput::SheetStep => return,
        RecipeOutput::Step { .. } => 0,
        RecipeOutput::Mesh { format, .. } => match format {
            MeshFormat::Obj => 1,
            MeshFormat::Stl => 2,
            MeshFormat::ThreeMf => 3,
            MeshFormat::Glb => 4,
        },
        RecipeOutput::PlanarDxf { .. } => 5,
        RecipeOutput::DrawingDxf { .. } => 6,
        RecipeOutput::Pdf => 7,
        RecipeOutput::ScheduleCsv { .. } => 8,
    };
    let old = kind;
    let caption = ui.label(text("Output format"));
    controls::inspector_combo(ui, "recipe-format")
        .selected_text(text(formats[kind]))
        .show_ui(ui, |ui| {
            for (i, label) in formats.into_iter().enumerate() {
                ui.selectable_value(&mut kind, i, text(label));
            }
        })
        .response
        .labelled_by(caption.id);
    if kind != old {
        let previous = output.clone();
        *output = match kind {
            0 => Recipe::step("STEP").output,
            1..=4 => RecipeOutput::Mesh {
                format: [
                    MeshFormat::Obj,
                    MeshFormat::Stl,
                    MeshFormat::ThreeMf,
                    MeshFormat::Glb,
                ][kind - 1],
                // glTF is defined in meters and is a named scene.
                units: if kind == 4 {
                    LengthUnit::Meter
                } else {
                    LengthUnit::Millimeter
                },
                hierarchy: HierarchyMode::SeparateParts,
                names: if kind == 4 {
                    NameHandling::ProductNames
                } else {
                    NameHandling::FileNamesOnly
                },
                aids: AidPolicy::IncludeAll,
                quality: Default::default(),
            },
            5 => RecipeOutput::PlanarDxf {
                units: LengthUnit::Millimeter,
                layers: Default::default(),
                aids: AidPolicy::IncludeAll,
            },
            6 => RecipeOutput::DrawingDxf {
                units: LengthUnit::Millimeter,
                layers: Default::default(),
            },
            7 => RecipeOutput::Pdf,
            _ => RecipeOutput::ScheduleCsv {
                schedule: ScheduleSpec::new(ScheduleKind::Bom),
            },
        };
        rename_generated(name, &previous, output);
    }
    if kind == 2 {
        ui.small(crate::localization::text("STL stores no unit: coordinates use the chosen unit, which is named in the file header."));
    }
    if kind == 4 {
        ui.small(crate::localization::text("GLB is a meter-scale scene with names, assembly groups, shared instance meshes and part colors; choose meters."));
    }
    if kind == 6 {
        ui.small(text(
            "Drawing DXF uses fixed layers such as VIEW_VISIBLE and DIMENSIONS.",
        ));
    }
    let step = matches!(output, RecipeOutput::Step { .. });
    match output {
        RecipeOutput::Step {
            units,
            hierarchy,
            names,
            aids,
        }
        | RecipeOutput::Mesh {
            units,
            hierarchy,
            names,
            aids,
            ..
        } => {
            units_control(ui, units, step);
            let caption = ui.label(text("Part-file layout"));
            controls::inspector_combo(ui, "export-hierarchy")
                .selected_text(text(match hierarchy {
                    HierarchyMode::SeparateParts => "Separate part files",
                    HierarchyMode::PreserveAssembly => "Preserve assembly",
                }))
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        hierarchy,
                        HierarchyMode::SeparateParts,
                        text("Separate part files"),
                    );
                    ui.selectable_value(
                        hierarchy,
                        HierarchyMode::PreserveAssembly,
                        text("Preserve assembly"),
                    );
                })
                .response
                .labelled_by(caption.id);
            let mut product = *names == NameHandling::ProductNames;
            if ui.checkbox(&mut product,crate::localization::text("Write product-name attributes")).on_hover_text(crate::localization::text("File naming is always separate. STEP product-name attributes are not yet supported")).changed(){*names=if product{NameHandling::ProductNames}else{NameHandling::FileNamesOnly};}
            aids_control(ui, aids);
        }
        RecipeOutput::PlanarDxf { units, aids, .. } => {
            units_control(ui, units, false);
            aids_control(ui, aids);
        }
        RecipeOutput::DrawingDxf { units, .. } => units_control(ui, units, false),
        RecipeOutput::Pdf | RecipeOutput::SheetStep => {}
        RecipeOutput::ScheduleCsv { schedule } => {
            crate::schedules::spec_controls(ui, "recipe-schedule", schedule);
            ui.small(crate::localization::text("Writes the whole project's schedule, exactly as Schedule CSV in Export → Common; the Part scope and pages do not apply."));
        }
    }
    if let RecipeOutput::Mesh { quality, .. } = output {
        number(ui, "Chord deviation", &mut quality.chord_deviation_mm, "mm");
        number(
            ui,
            "Angular deviation",
            &mut quality.angular_deviation_deg,
            "deg",
        );
    }
    if let RecipeOutput::PlanarDxf { layers, .. } = output {
        for (label, value) in [
            ("Outer cut layer", &mut layers.cut),
            ("Circular-hole center layer", &mut layers.construction),
            ("Annotation layer", &mut layers.annotation),
        ] {
            recipe_text(ui, label, value);
        }
        ui.small(crate::localization::localized_format!("Internal cut loops use {}_INNER. No bend records or machining depths are inferred.", "Innere Schnittkonturen verwenden {}_INNER. Biegedaten und Bearbeitungstiefen werden daraus nicht abgeleitet.", layers.cut));
    }
}
fn units_control(ui: &mut egui::Ui, units: &mut LengthUnit, step: bool) {
    let caption = ui.label(text("Units"));
    let response = controls::inspector_combo(ui, "export-units")
        .selected_text(crate::localization::feedback(format!("{units:?}")))
        .show_ui(ui, |ui| {
            for u in [
                LengthUnit::Millimeter,
                LengthUnit::Centimeter,
                LengthUnit::Meter,
                LengthUnit::Inch,
            ] {
                ui.selectable_value(units, u, crate::localization::feedback(format!("{u:?}")));
            }
        })
        .response
        .labelled_by(caption.id);
    if step {
        response.on_hover_text(crate::localization::text(
            "STEP currently supports millimeters; other units are explicitly rejected in Preview",
        ));
    }
}
fn aids_control(ui: &mut egui::Ui, aids: &mut AidPolicy) {
    let mut exclude = *aids == AidPolicy::ExcludeRemovable;
    if ui.checkbox(&mut exclude,crate::localization::text("Exclude removable design aids")).on_hover_text(crate::localization::text("Leave out Parts produced by FDM aid features (tabs, bridges, supports). Aids are classified by their feature, never by name or tag; the preview lists what was left out")).changed(){*aids=if exclude{AidPolicy::ExcludeRemovable}else{AidPolicy::IncludeAll};}
}
/// A recipe still named after its old format follows the new one; an
/// authored name is kept, and Preview shows the actual format beside it.
pub(super) fn rename_generated(name: &mut String, previous: &RecipeOutput, output: &RecipeOutput) {
    if previous.is_generated_name(name) {
        *name = output.format_label().into();
    }
}
/// How a filename template reads, for the naming section.
pub(super) fn naming_help(template: &str) -> String {
    let base = if template == DEFAULT_NAMING_TEMPLATE {
        "Readable names: project and Part, e.g. Cabinet_Side_panel.step; the extension names the format."
    } else {
        "Custom template."
    };
    format!(
        "{base} Outputs that would share a name each get a short 6-character suffix from their \
         identity, e.g. _3fa9c2, so nothing is overwritten. The bundle folder and its manifest \
         keep the full Part, occurrence, source and provider identities."
    )
}

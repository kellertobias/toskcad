use super::PANEL_STOCK_NAME;
use crate::{controls, modeling::names::GeneratedNames, numeric_field::NumericField};
use eframe::egui::{self, Color32};
use multicad_core::{
    commands::{Actor, Channel, Prepared, Session, SessionStamp},
    document::{Entity, EntityData, EntityId},
    materials::*,
};
use std::collections::BTreeMap;
mod paneling;
mod preview;
mod sample;

/// Materials ribbon commands: tool id, label and icon, in ribbon order.
pub(crate) const NEW_DEFINITIONS: [(&str, &str, crate::icons::Icon); 7] = [
    ("new-material", "New material", crate::icons::Icon::Filled),
    (
        "new-panel-stock",
        "New panel stock",
        crate::icons::Icon::Rectangle,
    ),
    (
        "new-sheet-stock",
        "New metal sheet stock",
        crate::icons::Icon::Page,
    ),
    (
        "new-profile-stock",
        "New profile stock",
        crate::icons::Icon::Extrude,
    ),
    (
        "new-print-stock",
        "New print stock",
        crate::icons::Icon::PrintPlate,
    ),
    (
        "new-appearance",
        "New appearance",
        crate::icons::Icon::VisibleEdges,
    ),
    ("new-hatch", "New hatch", crate::icons::Icon::Grid),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    Materials,
    PanelStock,
    SheetStock,
    ProfileStock,
    PrintStock,
    Appearances,
    Hatches,
}
impl Category {
    const ALL: [Self; 7] = [
        Self::Materials,
        Self::PanelStock,
        Self::SheetStock,
        Self::ProfileStock,
        Self::PrintStock,
        Self::Appearances,
        Self::Hatches,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Materials => "Materials",
            Self::PanelStock => "Panel stock",
            Self::SheetStock => "Metal sheet stock",
            Self::ProfileStock => "Profile stock",
            Self::PrintStock => "Print stock",
            Self::Appearances => "Appearances",
            Self::Hatches => "Hatches",
        }
    }

    /// Group heading shown above the first category of each group.
    fn group(self) -> Option<&'static str> {
        match self {
            Self::PanelStock => Some("Stock definitions"),
            Self::Appearances => Some("Appearance and drawing"),
            _ => None,
        }
    }

    fn for_entity(entity: &Entity) -> Option<Self> {
        if matches!(entity.data, EntityData::Material { .. }) {
            return Some(Self::Materials);
        }
        Some(match read(entity).ok().flatten()? {
            LibraryDefinition::Stock(stock) => match stock.specification {
                StockKind::Panel { .. } => Self::PanelStock,
                StockKind::Sheet { .. } => Self::SheetStock,
                StockKind::Profile { .. } => Self::ProfileStock,
                StockKind::Print { .. } => Self::PrintStock,
            },
            LibraryDefinition::Appearance(_) => Self::Appearances,
            LibraryDefinition::Hatch(_) => Self::Hatches,
            _ => return None,
        })
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolStock {
    Panel,
    Sheet,
    Profile,
    Batten,
}
impl ToolStock {
    pub(crate) fn label(self) -> &'static str {
        crate::localization::text(match self {
            Self::Panel => "Create panel stock…",
            Self::Sheet => "Create metal sheet stock…",
            Self::Profile => "Create tube or profile stock…",
            Self::Batten => "Create solid rectangular stock…",
        })
    }

    /// Primary action used in place of a stock picker with no compatible entries.
    pub(crate) fn show_empty_state(self, ui: &mut egui::Ui) -> bool {
        let (explanation, action) = match self {
            Self::Panel => (
                "No panel stock is available in this project.",
                "Create your first panel stock",
            ),
            Self::Sheet => (
                "No sheet metal stock is available in this project.",
                "Create sheet metal stock",
            ),
            Self::Profile => (
                "No profile stock is available in this project.",
                "Create profile stock",
            ),
            Self::Batten => (
                "Battens need solid rectangular stock. This project has no compatible profile.",
                "Create batten stock",
            ),
        };
        ui.small(crate::localization::text(explanation));
        ui.add_sized(
            [crate::controls::inspector_width(ui), 30.],
            egui::Button::new(crate::localization::text(action))
                .fill(ui.visuals().selection.bg_fill),
        )
        .clicked()
    }
}
#[derive(Clone, PartialEq)]
struct Draft {
    entity: Entity,
    style: Option<(EntityId, MaterialStyle)>,
    stock_appearance: Option<(EntityId, StockAppearance)>,
    /// A new manufacturing material created together with a stock draft when
    /// the document has none yet (CAD-160). Committed in the same transaction.
    companion: Option<Entity>,
    malformed_numbers: BTreeMap<&'static str, String>,
}
/// Why the section-sketch modal opens (CAD-385).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SectionRequest {
    /// The author chose "Based on sketch": start from the current preset.
    Fresh,
    /// Reopen the stock's owned section sketch.
    Edit,
}
#[derive(Default)]
pub struct LibraryEditor {
    draft: Option<Draft>,
    /// The open section-sketch modal and the draft it belongs to.
    section: Option<(super::section_editor::SectionEditor, EntityId)>,
    original: Option<Draft>,
    revision: u64,
    document: Option<EntityId>,
    error: Option<String>,
    diagnostics: Option<(SessionStamp, Vec<Diagnostic>)>,
    guard: Option<SessionStamp>,
    preview: preview::Lane,
    confirm_on_ready: Option<Channel>,
    reveal_category: Option<Category>,
    catalog: Option<(SessionStamp, [Vec<EntityId>; Category::ALL.len()])>,
    swatches: BTreeMap<EntityId, [u8; 4]>,
    /// Committed stock → material links for the tree relationship lines.
    stock_materials: BTreeMap<EntityId, EntityId>,
}
impl LibraryEditor {
    pub fn cancel(&mut self) {
        self.section = None;
        self.preview.clear();
        self.confirm_on_ready = None;
        self.reveal_category = None;
        self.catalog = None;
        self.draft = None;
        self.original = None;
        self.error = None;
        self.guard = None;
        self.document = None;
        self.diagnostics = None;
    }
    pub fn dirty(&self) -> bool {
        self.draft != self.original
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn open(&mut self, s: &Session) {
        if !self.dirty()
            && self
                .guard
                .as_ref()
                .is_none_or(|guard| s.validate_stamp(guard).is_err())
        {
            let selected = self
                .draft
                .as_ref()
                .and_then(|d| s.document().get(d.entity.id))
                .cloned();
            self.draft = None;
            self.original = None;
            self.preview.clear();
            self.document = Some(s.document().id());
            self.revision = s.revision();
            self.guard = Some(s.stamp());
            if let Some(entity) = selected {
                self.select(s, entity);
            }
        }
    }
    fn select(&mut self, s: &Session, entity: Entity) {
        self.preview.clear();
        self.confirm_on_ready = None;
        self.reveal_category = Category::for_entity(&entity);
        let style = if matches!(entity.data, EntityData::Material { .. }) {
            material_style(s.document(), entity.id).ok().flatten()
        } else {
            None
        };
        let stock_appearance = stock_material(&entity)
            .and_then(|_| stock_appearance(s.document(), entity.id).ok().flatten());
        self.draft = Some(Draft {
            entity,
            style,
            stock_appearance,
            companion: None,
            malformed_numbers: BTreeMap::new(),
        });
        self.original = self.draft.clone();
        self.revision = s.revision();
        self.document = Some(s.document().id());
        self.guard = Some(s.stamp());
        self.error = None;
    }
    fn create(&mut self, s: &Session, kind: usize) {
        self.preview.clear();
        self.confirm_on_ready = None;
        let id = EntityId::new();
        let mut companion = None;
        let entity = match kind {
            0 => new_material("New material"),
            1 => {
                // Never let the stock point at itself: with no material in the
                // document, draft a companion material committed alongside it.
                let material = s
                    .document()
                    .entities()
                    .find(|e| matches!(e.data, EntityData::Material { .. }))
                    .map(|e| e.id)
                    .unwrap_or_else(|| {
                        let material = new_material("Stock material");
                        let material_id = material.id;
                        companion = Some(material);
                        material_id
                    });
                LibraryDefinition::Stock(Stock {
                    material,
                    paneling: None,
                    specification: stock_default(0),
                })
                .entity(id, "New stock")
                .expect("finite defaults")
            }
            2 => LibraryDefinition::Appearance(Appearance::default())
                .entity(id, "New appearance")
                .expect("finite defaults"),
            _ => LibraryDefinition::Hatch(HatchStyle::default())
                .entity(id, "New hatch")
                .expect("finite defaults"),
        };
        self.reveal_category = Category::for_entity(&entity);
        self.draft = Some(Draft {
            entity,
            style: None,
            stock_appearance: None,
            companion,
            malformed_numbers: BTreeMap::new(),
        });
        self.original = None;
        self.document = Some(s.document().id());
        self.revision = s.revision();
        self.guard = Some(s.stamp());
        self.error = None;
    }
    fn prepare(&self, s: &Session, channel: Channel) -> Result<Prepared, String> {
        s.validate_stamp(self.guard.as_ref().ok_or("Open Project Materials first")?)
            .map_err(|e| e.to_string())?;
        if self.document != Some(s.document().id()) {
            return Err("Library draft belongs to another document".into());
        }
        let d = self
            .draft
            .as_ref()
            .ok_or("Choose or create a definition first")?;
        if !d.malformed_numbers.is_empty() {
            return Err("Correct the highlighted numbers before applying".into());
        }
        if let Some(problem) = missing_prerequisite(d, s.document()) {
            return Err(problem);
        }
        let mut entities = Vec::new();
        if let Some(material) = d
            .companion
            .as_ref()
            .filter(|m| stock_material(&d.entity) == Some(m.id))
        {
            entities.push(material.clone());
        }
        entities.push(d.entity.clone());
        if let Some((id, style)) = &d.style {
            entities.push(
                LibraryDefinition::MaterialStyle(style.clone())
                    .entity(*id, "Material defaults")
                    .map_err(|e| e.to_string())?,
            );
        }
        if let Some((id, appearance)) = d.stock_appearance {
            entities.push(
                LibraryDefinition::StockAppearance(appearance)
                    .entity(id, "Stock appearance")
                    .map_err(|e| e.to_string())?,
            );
        }
        prepare_library(s, self.revision, Actor::local(channel), &entities)
            .map_err(|e| e.to_string())
    }
    fn create_stock(&mut self, s: &Session, kind: usize) {
        let name = if kind == 0 {
            GeneratedNames::new(s.document()).numbered(PANEL_STOCK_NAME, "")
        } else {
            [
                "New metal sheet stock",
                "New profile stock",
                "New print stock",
            ][kind - 1]
                .to_owned()
        };
        self.create_stock_from(s, &name, stock_default(kind));
    }
    fn create_stock_from(&mut self, s: &Session, name: &str, specification: StockKind) {
        let wood = matches!(specification, StockKind::Panel { .. });
        self.create(s, 1);
        let draft = self.draft.as_mut().expect("created stock");
        let material = stock_material(&draft.entity).expect("stock material");
        if let EntityData::Extension { definition, inputs } = &mut draft.entity.data {
            let stock = LibraryDefinition::Stock(Stock {
                material,
                paneling: None,
                specification,
            });
            definition.data = serde_json::to_value(&stock).expect("stock draft");
            *inputs = stock.links();
        }
        draft.entity.name = name.into();
        // A panel stock's companion material is wood (CAD-372). Existing
        // materials, and colors already chosen, are never recolored.
        if wood
            && let Some(material) = draft.companion.as_mut()
            && let EntityData::Material { color_rgba, .. } = &mut material.data
        {
            material.name = "Wood".into();
            *color_rgba = WOOD_COLOR;
        }
        self.reveal_category = Category::for_entity(&draft.entity);
    }
    pub(crate) fn for_model_stock(s: &Session, kind: ToolStock) -> Self {
        let mut editor = Self::default();
        match kind {
            ToolStock::Panel => editor.create_stock(s, 0),
            ToolStock::Sheet => editor.create_stock(s, 1),
            ToolStock::Profile => editor.create_stock(s, 2),
            ToolStock::Batten => editor.create_stock_from(
                s,
                crate::localization::text("New solid rectangular stock"),
                StockKind::Profile {
                    designation: crate::localization::text("Solid rectangular bar").into(),
                    length_mm: 6000.,
                    width_mm: 30.,
                    height_mm: 30.,
                    wall_mm: None,
                    shape: ProfileShape::Rectangular,
                    section: None,
                    corner_radius_mm: None,
                    web_mm: None,
                    standard_size: None,
                    saw_kerf_mm: None,
                },
            ),
        }
        editor
    }
    pub(crate) fn show_model_stock(&mut self, ui: &mut egui::Ui, s: &Session, kind: ToolStock) {
        controls::inspector_tool_label(ui, kind.label().trim_end_matches('…'));
        ui.small(crate::localization::text(
            "Save a shared Project definition and select it in the current Model tool.",
        ));
        let mut request = None;
        if let Some(draft) = &mut self.draft {
            ui.push_id(draft.entity.id, |ui| {
                edit_draft(ui, s, draft, Some(kind), false, &mut request)
            });
        }
        if let Some(error) = &self.error {
            ui.colored_label(Color32::LIGHT_RED, crate::localization::feedback(error));
        }
        self.section_modal(ui.ctx(), request);
    }
    /// Open the section modal on request, show it, and return its result
    /// to the stock draft. Nothing is committed here; Apply commits.
    fn section_modal(&mut self, ctx: &egui::Context, request: Option<SectionRequest>) {
        use super::section_editor::{Outcome, SectionEditor};
        if let (Some(request), Some(draft)) = (request, &self.draft)
            && let Some(LibraryDefinition::Stock(stock)) = draft_definition(draft)
        {
            let editor = match (&stock.specification, request) {
                (
                    StockKind::Profile {
                        section: Some(section),
                        ..
                    },
                    SectionRequest::Edit,
                ) => SectionEditor::new(section.sketch.clone()),
                (specification, _) => SectionEditor::seeded(specification),
            };
            self.section = Some((editor, draft.entity.id));
        }
        let Some((editor, owner)) = &mut self.section else {
            return;
        };
        let owner = *owner;
        let Some(outcome) = editor.show(ctx) else {
            return;
        };
        self.section = None;
        let Outcome::Finished(solved) = outcome else {
            // Cancel discards the modal copy; the stock draft is unchanged.
            return;
        };
        let Some(draft) = self.draft.as_mut().filter(|d| d.entity.id == owner) else {
            return;
        };
        let Some(LibraryDefinition::Stock(mut stock)) = draft_definition(draft) else {
            return;
        };
        if let StockKind::Profile {
            width_mm,
            height_mm,
            wall_mm,
            shape,
            section,
            ..
        } = &mut stock.specification
        {
            [*width_mm, *height_mm] = solved.section.size_mm;
            *wall_mm = None;
            *shape = ProfileShape::Sketch;
            *section = Some(Box::new(multicad_core::materials::ProfileSketch {
                sketch: solved.sketch,
            }));
            draft
                .malformed_numbers
                .retain(|key, _| !key.starts_with("stock."));
        }
        let definition = LibraryDefinition::Stock(stock);
        if let EntityData::Extension {
            definition: wire,
            inputs,
        } = &mut draft.entity.data
        {
            wire.data = serde_json::to_value(&definition).expect("serializable stock draft");
            *inputs = definition.links();
        }
        self.error = None;
    }
    #[cfg(test)]
    pub(crate) fn section_editor(&mut self) -> Option<&mut super::section_editor::SectionEditor> {
        self.section.as_mut().map(|(editor, _)| editor)
    }
    pub(crate) fn prepare_model_stock(&self, s: &Session) -> Result<(EntityId, Prepared), String> {
        let draft = self
            .draft
            .as_ref()
            .ok_or("Start a stock definition first")?;
        let EntityData::Extension { definition, .. } = &draft.entity.data else {
            return Err("Choose a stock definition".into());
        };
        let definition: LibraryDefinition = serde_json::from_value(definition.data.clone())
            .map_err(|_| "Enter valid stock dimensions")?;
        let LibraryDefinition::Stock(stock) = &definition else {
            return Err("Choose a stock definition".into());
        };
        if draft.entity.name.trim().is_empty() {
            return Err("Enter a stock name".into());
        }
        if draft.companion.as_ref().is_some_and(|material| {
            material.id == stock.material && material.name.trim().is_empty()
        }) {
            return Err("Enter a manufacturing material name".into());
        }
        if definition.validate().is_err() {
            return Err(match stock.specification {
                StockKind::Panel { .. } => "Enter positive panel thickness, length, and width.",
                StockKind::Sheet { .. } => "Enter positive sheet dimensions, a nonnegative bend radius, and a K factor from 0 to 1.",
                StockKind::Profile { shape: ProfileShape::ItemLine8_40x40, .. } =>
                    "Enter a designation and a stock length above 0 and at most 6000 mm.",
                _ => "Enter a designation and positive section dimensions. Wall thickness must be positive and no more than half the smaller section dimension.",
            }.into());
        }
        self.prepare(s, Channel::Ui)
            .map(|prepared| (draft.entity.id, prepared))
    }
    pub(crate) fn model_stock_error(&mut self, error: String) {
        self.error = Some(error);
    }
    pub(crate) fn valid_draft(&self) -> bool {
        let Some(draft) = &self.draft else {
            return true;
        };
        if !valid_definition_name(&draft.entity.name) || !draft.malformed_numbers.is_empty() {
            return false;
        }
        match &draft.entity.data {
            EntityData::Material { density_kg_m3, .. } => {
                density_kg_m3.is_none_or(|value| value.is_finite() && value > 0.)
            }
            EntityData::Extension { .. } => draft_definition(draft).is_some_and(|definition| {
                definition.validate().is_ok()
                    && draft.companion.as_ref().is_none_or(|material| {
                        stock_material(&draft.entity) != Some(material.id)
                            || valid_definition_name(&material.name)
                    })
            }),
            _ => true,
        }
    }
    /// Start a new shared definition from a Materials ribbon command.
    pub(crate) fn create_definition(&mut self, s: &Session, id: &str) -> Result<(), String> {
        let kind = NEW_DEFINITIONS
            .iter()
            .position(|(tool, ..)| *tool == id)
            .ok_or_else(|| format!("Unknown definition command {id}"))?;
        match kind {
            1..=4 => self.create_stock(s, kind - 1),
            5 => self.create(s, 2),
            6 => self.create(s, 3),
            _ => self.create(s, 0),
        }
        Ok(())
    }

    pub fn show_inline(
        &mut self,
        ui: &mut egui::Ui,
        s: &mut Session,
        resources: &multicad_core::project_file::ProjectResources,
        editable: bool,
    ) {
        if self.show_inline_with_start(ui, s, resources, editable)
            && let Err(error) = self.create_definition(s, "new-material")
        {
            self.error = Some(error);
        }
    }

    pub(crate) fn show_inline_with_start(
        &mut self,
        ui: &mut egui::Ui,
        s: &mut Session,
        resources: &multicad_core::project_file::ProjectResources,
        editable: bool,
    ) -> bool {
        self.open(s);
        self.poll(s, resources);
        if !self.pending()
            && let Some(channel) = self.confirm_on_ready.take()
            && self.can_apply(s, resources)
            && let Err(error) = self.apply(s, resources, channel)
        {
            self.error = Some(error);
        }

        let has_definitions =
            crate::controls::sidebar(ui, egui::Panel::left("project-material-tree"))
                .frame(
                    egui::Frame::new()
                        .fill(crate::theme::PANEL)
                        .inner_margin(crate::theme::SIDEBAR_MARGIN),
                )
                .show(ui, |ui| self.show_tree(ui, s, editable))
                .inner;
        crate::controls::sidebar(ui, egui::Panel::right("project-material-preview"))
            .frame(
                egui::Frame::new()
                    .fill(crate::theme::PANEL)
                    .inner_margin(crate::theme::SIDEBAR_MARGIN),
            )
            .show(ui, |ui| {
                if let Some(draft) = &self.draft {
                    sample::show(ui, s.document(), draft);
                }
            });

        use crate::inspector_actions::{self, Button, Owner};
        let dirty = self.dirty();
        let can_apply = editable && self.can_confirm(s);
        let pending = self.pending().then_some("Checking affected geometry…");
        let mut clicks = inspector_actions::Clicks::default();
        let mut start_material = false;
        let accent = ui.visuals().selection.bg_fill;
        inspector_actions::scope_with_preview(
            ui,
            dirty.then_some(Owner::Materials),
            accent,
            true,
            |ui| {
                if dirty {
                    clicks = inspector_actions::row_with_progress(
                        ui,
                        Owner::Materials,
                        None,
                        Button::new(
                            crate::localization::text("Apply"),
                            can_apply,
                            "Apply the current definition",
                        ),
                        Button::new(
                            crate::localization::text("Discard"),
                            true,
                            "Discard edits to this definition",
                        ),
                        pending,
                    );
                }
                egui::Frame::new()
                    .inner_margin(crate::theme::CONTENT_MARGIN)
                    .show(ui, |ui| {
                        if self.draft.is_some() {
                            controls::panel_heading(ui, crate::localization::text("Configuration"));
                            ui.add_space(8.);
                        }
                        if !editable {
                            ui.colored_label(
                                Color32::LIGHT_YELLOW,
                                "Finish the pending parameter edits before editing definitions.",
                            );
                        }
                        if let Some(error) = &self.error {
                            ui.colored_label(
                                Color32::LIGHT_RED,
                                crate::localization::feedback(error),
                            );
                        }
                        if self.pending() {
                            ui.horizontal_wrapped(|ui| {
                                ui.spinner();
                                ui.small(crate::localization::text("Checking affected geometry…"));
                            });
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(16));
                        }
                        if self
                            .guard
                            .as_ref()
                            .is_none_or(|g| s.validate_stamp(g).is_err())
                        {
                            ui.colored_label(
                            Color32::LIGHT_YELLOW,
                            "The project changed. Discard this draft and reopen the definition.",
                        );
                        }
                        if self.draft.is_some() {
                            self.show_definition_editor(
                                ui,
                                s,
                                editable && self.confirm_on_ready.is_none(),
                            );
                        }
                        self.show_diagnostics(ui, s);
                        if self.draft.is_none() {
                            let region = ui.available_rect_before_wrap();
                            let (title, description, action) = if has_definitions {
                                ("No definition selected", "Select a definition from the list to see its settings and preview.", None)
                            } else {
                                ("No material definitions yet", "Materials can be reused by parts and stock definitions in this project.", Some(("Create your first material", editable)))
                            };
                            start_material = controls::workspace_empty(ui, region, title, description, action);
                        }
                    });
            },
        );
        if clicks.cancel {
            self.discard(s);
        } else if clicks.apply
            && let Err(error) = self.confirm(s, resources, Channel::Ui)
        {
            self.error = Some(error);
        }
        if clicks.cancel || clicks.apply {
            ui.ctx().request_repaint();
        }
        start_material
    }

    fn show_tree(&mut self, ui: &mut egui::Ui, s: &Session, editable: bool) -> bool {
        if self
            .catalog
            .as_ref()
            .is_none_or(|(stamp, _)| *stamp != s.stamp())
        {
            let mut categories: [Vec<&Entity>; Category::ALL.len()] = Default::default();
            for entity in s.document().entities() {
                if let Some(category) = Category::for_entity(entity) {
                    categories[category as usize].push(entity);
                }
            }
            let catalog = categories.map(|mut entries| {
                entries.sort_unstable_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
                entries.into_iter().map(|entry| entry.id).collect()
            });
            // Swatches use the same canonical resolution as the model view:
            // the material base color unless a Material style links an
            // Appearance (CAD-379).
            let resolver = Resolver::new(s.document()).ok();
            self.swatches = s
                .document()
                .entities()
                .filter(|entry| matches!(entry.data, EntityData::Material { .. }))
                .filter_map(|entry| {
                    let resolved = resolver.as_ref()?.resolve_material(entry.id).ok()?;
                    Some((entry.id, resolved.appearance.color_rgba))
                })
                .collect();
            self.stock_materials = s
                .document()
                .entities()
                .filter_map(|entry| Some((entry.id, stock_material(entry)?)))
                .collect();
            self.catalog = Some((s.stamp(), catalog));
        }
        let (_, catalog) = self.catalog.as_ref().expect("current definition catalog");
        let has_definitions = catalog.iter().any(|entries| !entries.is_empty());
        let selected = self.draft.as_ref().map(|draft| draft.entity.id);
        let new_draft = self.draft.as_ref().filter(|_| self.original.is_none());
        let draft_category = new_draft.and_then(|draft| Category::for_entity(&draft.entity));
        let can_select = editable && !self.dirty();
        let reveal = self.reveal_category.take();
        let mut selection = None;
        crate::controls::panel_heading(ui, "Materials and stock");
        ui.small(crate::localization::text(
            "Shared Project definitions. Stock rows name the material they use.",
        ));
        ui.add_space(8.);
        let stock_materials = &self.stock_materials;
        let swatches = &self.swatches;
        egui::ScrollArea::vertical()
            .id_salt("project-material-tree-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (category, entries) in Category::ALL.into_iter().zip(catalog) {
                    if let Some(group) = category.group() {
                        ui.add_space(6.);
                        ui.label(egui::RichText::new(group).small().strong().weak());
                    }
                    egui::CollapsingHeader::new(category.label())
                        .id_salt(category as usize)
                        .default_open(category == Category::Materials)
                        .open((reveal == Some(category)).then_some(true))
                        .show(ui, |ui| {
                            let new_draft = new_draft.filter(|_| draft_category == Some(category));
                            if entries.is_empty() && new_draft.is_none() {
                                ui.vertical_centered(|ui| {
                                    ui.weak(crate::localization::text("No materials"));
                                });
                            }
                            for entry in entries.iter().filter_map(|&id| s.document().get(id)) {
                                let response = definition_row(
                                    ui,
                                    s.document(),
                                    swatches,
                                    stock_materials,
                                    entry,
                                    selected == Some(entry.id),
                                    can_select,
                                );
                                if reveal == Some(category) && selected == Some(entry.id) {
                                    response.scroll_to_me(Some(egui::Align::Center));
                                }
                                if response.clicked() {
                                    selection = Some(entry);
                                }
                            }
                            if let Some(draft) = new_draft {
                                definition_row(
                                    ui,
                                    s.document(),
                                    swatches,
                                    stock_materials,
                                    &draft.entity,
                                    true,
                                    false,
                                );
                            }
                        });
                }
            });
        if let Some(entity) = selection {
            self.select(s, entity.clone());
        }
        has_definitions
    }

    fn show_diagnostics(&mut self, ui: &mut egui::Ui, s: &Session) {
        if self
            .diagnostics
            .as_ref()
            .is_none_or(|(stamp, _)| *stamp != s.stamp())
        {
            self.diagnostics = Some((s.stamp(), diagnostics(s.document()).unwrap_or_default()));
        }
        if let Some((_, issues)) = &self.diagnostics
            && !issues.is_empty()
        {
            ui.add_space(8.);
            ui.collapsing(format!("Definition diagnostics ({})", issues.len()), |ui| {
                for issue in issues {
                    ui.colored_label(
                        Color32::LIGHT_YELLOW,
                        format!("{}: {}", issue.role, issue.message),
                    );
                }
            });
        }
    }
    fn show_definition_editor(&mut self, ui: &mut egui::Ui, s: &Session, editable: bool) {
        let can_open = editable && !self.dirty() && self.original.is_some();
        let mut open = None;
        let mut request = None;
        ui.add_enabled_ui(editable, |ui| {
            if let Some(draft) = &mut self.draft {
                // The draft notice and compact/roomy layouts change the parent
                // UI. Keep field focus with this definition across both.
                let id = egui::Id::new((
                    "project-material-editor",
                    s.document().id(),
                    draft.entity.id,
                ));
                open = ui
                    .scope_builder(egui::UiBuilder::new().id(id), |ui| {
                        edit_draft(ui, s, draft, None, can_open, &mut request)
                    })
                    .inner;
            }
        });
        if editable {
            self.section_modal(ui.ctx(), request);
        }
        if let Some(entity) = open.and_then(|id| s.document().get(id)) {
            self.select(s, entity.clone());
        }
    }
}
fn draft_definition(draft: &Draft) -> Option<LibraryDefinition> {
    let EntityData::Extension { definition, .. } = &draft.entity.data else {
        return None;
    };
    serde_json::from_value(definition.data.clone()).ok()
}

fn valid_definition_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 1024
}

fn definition_name_error(ui: &mut egui::Ui, name: &str) {
    if !valid_definition_name(name) {
        ui.colored_label(
            ui.visuals().error_fg_color,
            crate::localization::text("Name must contain 1–1024 bytes"),
        );
    }
}

fn definition_text(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    multiline: bool,
) -> egui::Response {
    let id = ui.make_persistent_id(label);
    let label = ui.label(crate::localization::text(label));
    let field = if multiline {
        egui::TextEdit::multiline(value).desired_rows(2)
    } else {
        crate::controls::inspector_text_edit(value)
    };
    ui.add(
        field
            .id(id)
            .desired_width(controls::inspector_width(ui))
            .min_size(egui::vec2(0., ui.spacing().interact_size.y)),
    )
    .labelled_by(label.id)
}
fn definition_row(
    ui: &mut egui::Ui,
    document: &multicad_core::document::Document,
    swatches: &BTreeMap<EntityId, [u8; 4]>,
    stock_materials: &BTreeMap<EntityId, EntityId>,
    entry: &Entity,
    selected: bool,
    enabled: bool,
) -> egui::Response {
    let category = Category::for_entity(entry);
    let material = stock_material(entry);
    let detail = row_detail(document, stock_materials, entry);
    ui.vertical(|ui| {
        let response = ui
            .horizontal(|ui| {
                let swatch = match category {
                    Some(Category::Materials) => Some(swatches.get(&entry.id).copied()),
                    Some(Category::Hatches | Category::Appearances) => Some(None),
                    // Stock shows its material's canonical appearance.
                    _ => material.map(|m| swatches.get(&m).copied()),
                };
                if let Some(color) = swatch {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(18., 18.), egui::Sense::hover());
                    match (category, color) {
                        (
                            Some(Category::Materials | Category::Hatches | Category::Appearances),
                            _,
                        ) => sample::paint_swatch(ui.painter(), rect, color, entry),
                        (_, Some(color)) => sample::paint_color(ui.painter(), rect, color),
                        (_, None) => sample::paint_missing(ui.painter(), rect),
                    }
                }
                ui.add_enabled(
                    enabled,
                    egui::Button::selectable(selected, &entry.name)
                        .min_size(egui::vec2(ui.available_width(), 26.))
                        .wrap(),
                )
            })
            .inner;
        // Profile stock says what it is in plain words, with its section
        // picture, so catalogue names never stand alone (CAD-434).
        if let Ok(Some(LibraryDefinition::Stock(stock))) = read(entry)
            && let Some(text) = super::profile_picker::description(&stock.specification)
        {
            ui.horizontal(|ui| {
                ui.add_space(22.);
                if let Some(section) = super::profile_picker::section(&stock.specification) {
                    super::profile_picker::picture(
                        ui,
                        egui::vec2(24., 18.),
                        &super::profile_picker::art(&section),
                    );
                }
                ui.label(egui::RichText::new(text).small());
            });
        }
        if let Some(detail) = &detail {
            ui.horizontal_wrapped(|ui| {
                ui.add_space(22.);
                ui.label(egui::RichText::new(detail).small().weak());
            });
        }
        match detail {
            Some(detail) => response.on_hover_text(detail),
            None => response,
        }
    })
    .inner
}

/// The relationship line under a tree row: stock names its material, and a
/// material says how many stock definitions use it (CAD-378).
fn row_detail(
    document: &multicad_core::document::Document,
    stock_materials: &BTreeMap<EntityId, EntityId>,
    entry: &Entity,
) -> Option<String> {
    if let Some(material) = stock_material(entry) {
        return Some(match document.get(material) {
            Some(m) if matches!(m.data, EntityData::Material { .. }) => {
                format!("Material: {}", m.name)
            }
            Some(_) | None if stock_materials.contains_key(&entry.id) => "Material: missing".into(),
            _ => "Material: new (applied with this stock)".into(),
        });
    }
    if matches!(entry.data, EntityData::Material { .. }) {
        let users = stock_materials.values().filter(|&&m| m == entry.id).count();
        return (users > 0).then(|| match users {
            1 => "Used by 1 stock definition".into(),
            n => format!("Used by {n} stock definitions"),
        });
    }
    None
}

/// Edits a draft in place. Returns a committed material to open when the user
/// follows a stock's "Edit material color" route (CAD-379).
fn edit_draft(
    ui: &mut egui::Ui,
    s: &Session,
    d: &mut Draft,
    model_stock: Option<ToolStock>,
    can_open_material: bool,
    section_request: &mut Option<SectionRequest>,
) -> Option<EntityId> {
    let mut open = None;
    controls::inspector_form_layout(ui);
    controls::form_section(ui, "Definition", None);
    definition_text(ui, "Name", &mut d.entity.name, false).on_hover_text(
        crate::localization::text("Library display name; assignments retain the stable ID"),
    );
    definition_name_error(ui, &d.entity.name);
    definition_text(ui, "Description", &mut d.entity.description, true);
    if let EntityData::Material {
        density_kg_m3,
        color_rgba,
        ..
    } = &mut d.entity.data
    {
        controls::form_section(ui, "Material properties", None);
        let mut density = density_kg_m3.is_some();
        if ui
            .checkbox(&mut density, crate::localization::text("Density (kg/m³)"))
            .on_hover_text(crate::localization::text(
                "Optional manufacturing density, independent of render appearance",
            ))
            .changed()
        {
            *density_kg_m3 = if density { Some(700.) } else { None };
            d.malformed_numbers.remove("Density");
        }
        if let Some(v) = density_kg_m3 {
            number(
                ui,
                "Density",
                v,
                "kg/m³",
                positive,
                &mut d.malformed_numbers,
            );
        }
        // The canonical material color: Model display, stock previews and
        // tree swatches all resolve it (CAD-379).
        controls::form_section(ui, "Appearance and hatch", None);
        ui.label(crate::localization::text("Appearance color"));
        let [r, g, b, alpha] = *color_rgba;
        let mut rgb = [r, g, b];
        ui.push_id("material-color", |ui| rgb_fields(ui, &mut rgb));
        *color_rgba = [rgb[0], rgb[1], rgb[2], alpha];
        let users = s
            .document()
            .entities()
            .filter(|e| stock_material(e) == Some(d.entity.id))
            .count();
        let parts = s
            .document()
            .entities()
            .filter(|e| matches!(e.data, EntityData::Part { material: Some(m), .. } if m == d.entity.id))
            .count();
        if users + parts > 0 {
            ui.small(shared_effect(users, parts));
        }
        if let Some(linked) = d
            .style
            .as_ref()
            .and_then(|(_, style)| style.appearance.as_ref())
            .and_then(|link| s.document().get(link.id))
        {
            ui.colored_label(
                Color32::LIGHT_YELLOW,
                format!(
                    "Model display uses the linked appearance '{}'. Set Default appearance to \
                     Inherit / none to show this color.",
                    linked.name
                ),
            );
        }
        let mut appearance = d
            .style
            .as_ref()
            .and_then(|(_, s)| s.appearance.as_ref().map(|r| r.id));
        let mut hatch = d
            .style
            .as_ref()
            .and_then(|(_, s)| s.hatch.as_ref().map(|r| r.id));
        let changed = choice(ui, "Default appearance", &mut appearance, s, 2)
            | choice(ui, "Default section hatch", &mut hatch, s, 3);
        let acknowledge = ui.button(crate::localization::text("Acknowledge current defaults")).on_hover_text(crate::localization::text("Review the live definitions, then acknowledge their current content without changing their IDs")).clicked();
        if changed || acknowledge {
            let capture =
                |id: Option<EntityId>| id.and_then(|id| LibraryRef::capture(s.document(), id).ok());
            let id = d.style.as_ref().map_or_else(EntityId::new, |v| v.0);
            d.style = Some((
                id,
                MaterialStyle {
                    material: d.entity.id,
                    appearance: capture(appearance),
                    hatch: capture(hatch),
                },
            ));
        }
    } else if let EntityData::Extension {
        definition: wire, ..
    } = &d.entity.data
        && let Ok(mut definition) = serde_json::from_value::<LibraryDefinition>(wire.data.clone())
    {
        match &mut definition {
            LibraryDefinition::Appearance(a) => {
                controls::form_section(ui, "Appearance", None);
                ui.label(crate::localization::text("Color"));
                let [r, g, b, alpha] = a.color_rgba;
                let mut rgb = [r, g, b];
                rgb_fields(ui, &mut rgb);
                a.color_rgba = [rgb[0], rgb[1], rgb[2], alpha];
                NumericField::new(crate::localization::text("Alpha"), "")
                    .id(ui.make_persistent_id("appearance-alpha"))
                    .value(ui, &mut a.color_rgba[3], 0..=u8::MAX);
                number(
                    ui,
                    "Roughness",
                    &mut a.roughness,
                    "",
                    ratio,
                    &mut d.malformed_numbers,
                );
                number(
                    ui,
                    "Metallic",
                    &mut a.metallic,
                    "",
                    ratio,
                    &mut d.malformed_numbers,
                );
            }
            LibraryDefinition::Hatch(h) => {
                controls::form_section(ui, "Pattern", None);
                sample::hatch_picker(ui, h);
                ui.label(crate::localization::text("Hatch color"));
                let mut rgb = h.color_rgb.unwrap_or([0; 3]);
                if rgb_fields(ui, &mut rgb) {
                    h.color_rgb = Some(rgb);
                }
                if h.color_rgb.is_some()
                    && ui
                        .small_button(crate::localization::text("Use default color"))
                        .clicked()
                {
                    h.color_rgb = None;
                }
                number(
                    ui,
                    "Angle",
                    &mut h.angle_deg,
                    "deg",
                    |_| None,
                    &mut d.malformed_numbers,
                );
                number(
                    ui,
                    "Spacing (paper)",
                    &mut h.spacing_mm,
                    "mm",
                    positive,
                    &mut d.malformed_numbers,
                );
                let spacing = h.spacing_mm;
                number(
                    ui,
                    "Line width (paper)",
                    &mut h.line_width_mm,
                    "mm",
                    |value| {
                        positive(value).or((value > spacing)
                            .then_some("Enter a line width no greater than the spacing"))
                    },
                    &mut d.malformed_numbers,
                );
            }
            LibraryDefinition::Stock(stock) => {
                controls::form_section(
                    ui,
                    "Material",
                    Some(if model_stock.is_some() {
                        "Edit this color on the material in Project → Materials."
                    } else {
                        "Stock shows the color of its manufacturing material."
                    }),
                );
                let pending = d.companion.as_mut().filter(|m| m.id == stock.material);
                let has_existing = s
                    .document()
                    .entities()
                    .any(|e| matches!(e.data, EntityData::Material { .. }));
                if let Some(material) = pending {
                    definition_text(
                        ui,
                        "Manufacturing material (new)",
                        &mut material.name,
                        false,
                    )
                    .on_hover_text(crate::localization::text(
                        "Created together with this stock in one undoable edit",
                    ));
                    definition_name_error(ui, &material.name);
                    controls::form_instruction(
                        ui,
                        "Apply creates this material and the stock together.",
                    );
                    if let EntityData::Material { color_rgba, .. } = &mut material.data {
                        ui.label(crate::localization::text("Material color"));
                        let [r, g, b, alpha] = *color_rgba;
                        let mut rgb = [r, g, b];
                        ui.push_id("companion-color", |ui| rgb_fields(ui, &mut rgb));
                        *color_rgba = [rgb[0], rgb[1], rgb[2], alpha];
                    }
                }
                if has_existing || d.companion.is_none() {
                    let mut material = Some(stock.material);
                    let label = if d.companion.is_some() {
                        "Use existing material instead"
                    } else {
                        "Manufacturing material"
                    };
                    choice(ui, label, &mut material, s, 0);
                    if let Some(id) = material {
                        stock.material = id;
                    }
                }
                if let Some(material) = s
                    .document()
                    .get(stock.material)
                    .filter(|m| matches!(m.data, EntityData::Material { .. }))
                {
                    open = material_color_route(
                        ui,
                        s,
                        material,
                        model_stock.is_none(),
                        can_open_material,
                    );
                }
                controls::form_section(ui, "Stock dimensions", model_stock.is_none().then_some(
                    "Tools that use this stock read its live thickness or section. Applying checks any affected geometry.",
                ));
                if model_stock.is_none() {
                    let mut kind = stock_index(&stock.specification);
                    let old = kind;
                    let kinds = ["Panel", "Metal sheet", "Profile", "Printed material"];
                    let label = ui.label(crate::localization::text("Stock type"));
                    controls::inspector_combo(ui, "stock-kind")
                        .selected_text(crate::localization::text(kinds[kind]))
                        .show_ui(ui, |ui| {
                            for (i, n) in kinds.into_iter().enumerate() {
                                ui.selectable_value(&mut kind, i, crate::localization::text(n));
                            }
                        })
                        .response
                        .labelled_by(label.id);
                    if old != kind {
                        stock.specification = stock_default(kind);
                        stock.paneling = None;
                        d.malformed_numbers.clear();
                        if kind == 3 {
                            set_stock_pattern(d, s, StockPattern::MaterialColor);
                        }
                    }
                }
                if !matches!(stock.specification, StockKind::Print { .. }) {
                    let current = d
                        .stock_appearance
                        .map_or_else(StockPattern::default, |(_, a)| a.pattern);
                    let mut pattern = current;
                    let label = ui.label(crate::localization::text("Stock appearance"));
                    controls::inspector_combo(ui, "stock-appearance")
                        .selected_text(crate::localization::text(current.label()))
                        .show_ui(ui, |ui| {
                            for choice in StockPattern::ALL {
                                ui.selectable_value(
                                    &mut pattern,
                                    choice,
                                    crate::localization::text(choice.label()),
                                );
                            }
                        })
                        .response
                        .labelled_by(label.id)
                        .on_hover_text(crate::localization::text(
                            "Surface and cut-edge appearance in the 3D view.",
                        ));
                    if pattern != current {
                        set_stock_pattern(d, s, pattern);
                    }
                }
                ui.push_id(stock_index(&stock.specification), |ui| {
                    stock_controls(
                        ui,
                        &mut stock.specification,
                        &mut stock.paneling,
                        model_stock == Some(ToolStock::Batten),
                        section_request,
                        &mut d.malformed_numbers,
                    )
                });
            }
            _ => {}
        }
        // Keep invalid numeric drafts editable; canonical validation runs on Apply.
        if let EntityData::Extension {
            definition: wire,
            inputs,
        } = &mut d.entity.data
        {
            wire.data = serde_json::to_value(&definition).expect("serializable library draft");
            *inputs = definition.links();
        }
    }
    open
}

fn set_stock_pattern(draft: &mut Draft, session: &Session, pattern: StockPattern) {
    let id = draft
        .stock_appearance
        .map_or_else(EntityId::new, |(id, _)| id);
    draft.stock_appearance = (pattern != StockPattern::MaterialColor
        || session.document().get(id).is_some())
    .then_some((
        id,
        StockAppearance {
            stock: draft.entity.id,
            pattern,
        },
    ));
}

/// "Used by …" text explaining that a material color is shared.
fn shared_effect(stocks: usize, parts: usize) -> String {
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut users = vec![];
    if stocks > 0 {
        users.push(plural(stocks, "stock definition", "stock definitions"));
    }
    if parts > 0 {
        users.push(plural(parts, "part", "parts"));
    }
    format!(
        "Shared: changing this color updates {} that use this material.",
        users.join(" and ")
    )
}

/// Shows a stock's material color (resolved canonically) and, in Project, a
/// direct route to edit that material. Stock never stores its own color.
fn material_color_route(
    ui: &mut egui::Ui,
    s: &Session,
    material: &Entity,
    project: bool,
    can_open: bool,
) -> Option<EntityId> {
    let color = Resolver::new(s.document())
        .and_then(|r| r.resolve_material(material.id))
        .map(|p| p.appearance.color_rgba)
        .ok();
    let mut open = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(crate::localization::text("Color (from material)"));
        let (rect, _) = ui.allocate_exact_size(egui::vec2(18., 18.), egui::Sense::hover());
        match color {
            Some(color) => {
                sample::paint_color(ui.painter(), rect, color);
                let [r, g, b, _] = color;
                ui.monospace(format!("#{r:02X}{g:02X}{b:02X}"));
            }
            None => sample::paint_missing(ui.painter(), rect),
        }
    });
    if project {
        let response = ui
            .add_enabled(
                can_open,
                egui::Button::new(crate::localization::localized_format!(
                    "Edit material color: {}",
                    "Materialfarbe bearbeiten: {}",
                    material.name
                )),
            )
            .on_hover_text(crate::localization::text(
                "Open the shared material; its color applies to every stock and part using it",
            ))
            .on_disabled_hover_text(crate::localization::text(
                "Apply or discard this stock edit first",
            ));
        if response.clicked() {
            open = Some(material.id);
        }
    }
    open
}
/// Default appearance for the wood material drafted with new panel stock:
/// a light oak tone.
pub(crate) const WOOD_COLOR: [u8; 4] = [196, 154, 108, 255];

fn new_material(name: &str) -> Entity {
    Entity::new(
        name,
        EntityData::Material {
            density_kg_m3: Some(700.),
            color_rgba: [150, 170, 190, 255],
            section_hatch: None,
        },
    )
}
fn stock_material(entity: &Entity) -> Option<EntityId> {
    let EntityData::Extension { definition, .. } = &entity.data else {
        return None;
    };
    match serde_json::from_value::<LibraryDefinition>(definition.data.clone()) {
        Ok(LibraryDefinition::Stock(stock)) => Some(stock.material),
        _ => None,
    }
}
/// Explains, by name, why a stock draft cannot be applied yet.
fn missing_prerequisite(d: &Draft, document: &multicad_core::document::Document) -> Option<String> {
    let material = stock_material(&d.entity)?;
    if d.companion.as_ref().is_some_and(|m| m.id == material) {
        return None;
    }
    let name = &d.entity.name;
    match document.get(material) {
        Some(e) if matches!(e.data, EntityData::Material { .. }) => None,
        Some(e) => Some(format!(
            "Stock '{name}' needs a manufacturing material, but '{}' is not a material.",
            e.name
        )),
        None => Some(format!(
            "Stock '{name}' needs a manufacturing material. Create or select a material first."
        )),
    }
}
pub(super) fn choice(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut Option<EntityId>,
    s: &Session,
    kind: usize,
) -> bool {
    let old = *value;
    let name = value
        .and_then(|id| s.document().get(id).map(|e| e.name.clone()))
        .unwrap_or_else(|| {
            if value.is_some() {
                crate::localization::text("Missing definition").into()
            } else {
                crate::localization::text("Inherit / none").into()
            }
        });
    let caption = ui.label(crate::localization::text(label));
    controls::inspector_combo(ui, label)
        .selected_text(name)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, crate::localization::text("Inherit / none"));
            for e in s.document().entities() {
                let eligible = match kind {
                    0 => matches!(e.data, EntityData::Material { .. }),
                    1 => matches!(read(e), Ok(Some(LibraryDefinition::Stock(_)))),
                    2 => matches!(read(e), Ok(Some(LibraryDefinition::Appearance(_)))),
                    _ => matches!(read(e), Ok(Some(LibraryDefinition::Hatch(_)))),
                };
                if eligible {
                    ui.selectable_value(value, Some(e.id), &e.name);
                }
            }
        })
        .response
        .labelled_by(caption.id)
        .on_hover_text(crate::localization::text(
            "Choose a reusable definition by its stable identity",
        ));
    old != *value
}
fn rgb_fields(ui: &mut egui::Ui, rgb: &mut [u8; 3]) -> bool {
    let before = *rgb;
    let id = ui.id().with("rgb-mode");
    let mut hex = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(id))
        .unwrap_or(false);
    ui.horizontal_wrapped(|ui| {
        ui.color_edit_button_srgb(rgb);
        ui.selectable_value(&mut hex, false, crate::localization::text("RGB"));
        ui.selectable_value(&mut hex, true, crate::localization::text("Hex"));
    });
    ui.ctx().data_mut(|data| data.insert_temp(id, hex));
    if hex {
        let field = id.with("hex-value");
        let [r, g, b] = *rgb;
        let mut value = ui
            .ctx()
            .data(|data| data.get_temp::<String>(field))
            .unwrap_or_else(|| format!("#{r:02X}{g:02X}{b:02X}"));
        let response = NumericField::new(crate::localization::text("Hex color"), "")
            .id(field)
            .hint("#RRGGBB")
            .show(ui, &mut value)
            .input;
        let focused = response.has_focus();
        let digits = value.trim();
        let digits = digits.strip_prefix('#').unwrap_or(digits);
        if let Some(packed) = (digits.len() == 6)
            .then(|| u32::from_str_radix(digits, 16).ok())
            .flatten()
        {
            let [_, r, g, b] = packed.to_be_bytes();
            *rgb = [r, g, b];
        } else if focused {
            ui.small(crate::localization::text("Enter six hexadecimal digits."));
        }
        ui.ctx().data_mut(|data| {
            if focused {
                data.insert_temp(field, value);
            } else {
                data.remove::<String>(field);
            }
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            for (label, channel) in ["R", "G", "B"].into_iter().zip(rgb.iter_mut()) {
                ui.add(egui::DragValue::new(channel).prefix(format!("{label} ")));
            }
        });
    }
    *rgb != before
}

fn number(
    ui: &mut egui::Ui,
    label: &'static str,
    value: &mut f64,
    unit: &str,
    validate: impl FnOnce(f64) -> Option<&'static str>,
    malformed: &mut BTreeMap<&'static str, String>,
) {
    let mut text = malformed.remove(label);
    NumericField::new(crate::localization::text(label), unit)
        .id(ui.make_persistent_id(label))
        .error(validate(*value))
        .draft_value(ui, value, &mut text);
    if let Some(text) = text {
        malformed.insert(label, text);
    }
}

fn positive(value: f64) -> Option<&'static str> {
    (value <= 0.).then_some("Enter a value greater than zero")
}

fn nonnegative(value: f64) -> Option<&'static str> {
    (value < 0.).then_some("Enter zero or a positive value")
}

fn ratio(value: f64) -> Option<&'static str> {
    (!(0. ..=1.).contains(&value)).then_some("Enter a value from 0 to 1")
}
fn stock_index(s: &StockKind) -> usize {
    match s {
        StockKind::Panel { .. } => 0,
        StockKind::Sheet { .. } => 1,
        StockKind::Profile { .. } => 2,
        StockKind::Print { .. } => 3,
    }
}
fn stock_default(i: usize) -> StockKind {
    match i {
        0 => StockKind::Panel {
            thickness_mm: 18.,
            length_mm: 2440.,
            width_mm: 1220.,
            grain: Grain::AlongLength,
        },
        1 => StockKind::Sheet {
            thickness_mm: 1.,
            length_mm: 2000.,
            width_mm: 1000.,
            inside_bend_radius_mm: 1.,
            k_factor: 0.4,
        },
        2 => StockKind::Profile {
            designation: "Rectangular tube".into(),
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
        _ => StockKind::Print {
            process: "FDM".into(),
            nozzle_mm: Some(0.4),
            layer_height_mm: 0.2,
        },
    }
}
fn stock_controls(
    ui: &mut egui::Ui,
    s: &mut StockKind,
    paneling: &mut Option<PanelStockLayout>,
    solid_rectangular: bool,
    section_request: &mut Option<SectionRequest>,
    malformed: &mut BTreeMap<&'static str, String>,
) {
    match s {
        StockKind::Panel {
            thickness_mm,
            length_mm,
            width_mm,
            grain,
        } => {
            let previous_dimensions = [*length_mm, *width_mm];
            for (label, value) in [
                ("Thickness", thickness_mm),
                ("Length", &mut *length_mm),
                ("Width", &mut *width_mm),
            ] {
                number(ui, label, value, "mm", positive, malformed);
            }
            let caption = ui.label(crate::localization::text("Grain direction"));
            let label = |grain| match grain {
                Grain::None => "No grain direction",
                Grain::AlongLength => "Along length",
                Grain::AcrossLength => "Across length",
            };
            controls::inspector_combo(ui, "grain")
                .selected_text(crate::localization::text(label(*grain)))
                .show_ui(ui, |ui| {
                    for g in [Grain::None, Grain::AlongLength, Grain::AcrossLength] {
                        ui.selectable_value(grain, g, crate::localization::text(label(g)));
                    }
                })
                .response
                .labelled_by(caption.id);
            paneling::show(
                ui,
                paneling,
                previous_dimensions,
                [*length_mm, *width_mm],
                malformed,
            );
        }
        StockKind::Sheet {
            thickness_mm,
            length_mm,
            width_mm,
            inside_bend_radius_mm,
            k_factor,
        } => {
            for (label, value) in [
                ("Thickness", thickness_mm),
                ("Length", length_mm),
                ("Width", width_mm),
            ] {
                number(ui, label, value, "mm", positive, malformed);
            }
            number(
                ui,
                "Inside bend radius",
                inside_bend_radius_mm,
                "mm",
                nonnegative,
                malformed,
            );
            number(ui, "K factor", k_factor, "", ratio, malformed);
        }
        StockKind::Profile { .. } => {
            profile_controls(ui, s, solid_rectangular, section_request, malformed)
        }
        StockKind::Print {
            process,
            nozzle_mm,
            layer_height_mm,
        } => {
            definition_text(ui, "Process", process, false);
            if process.trim().is_empty() || process.len() > 256 {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    crate::localization::text("Enter a process name with 1–256 bytes"),
                );
            }
            if let Some(v) = nozzle_mm {
                number(ui, "Nozzle", v, "mm", positive, malformed);
            }
            number(
                ui,
                "Layer height",
                layer_height_mm,
                "mm",
                positive,
                malformed,
            );
        }
    }
}

/// Profile stock in the order a user decides it (CAD-434): the section type
/// with its picture, the dimensioned section with linked fields, the
/// designation, and last the bar length it is bought in. Member lengths come
/// from the drawn path or placement, never from this form.
fn profile_controls(
    ui: &mut egui::Ui,
    spec: &mut StockKind,
    solid_rectangular: bool,
    section_request: &mut Option<SectionRequest>,
    malformed: &mut BTreeMap<&'static str, String>,
) {
    use super::profile_picker as picker;
    let mut link = picker::link_state(ui);
    let snapshot = spec.clone();
    {
        let StockKind::Profile {
            width_mm,
            height_mm,
            wall_mm,
            shape,
            section,
            corner_radius_mm,
            web_mm,
            standard_size,
            ..
        } = spec
        else {
            return;
        };
        let previous_shape = *shape;
        if !solid_rectangular {
            picker::type_picker(ui, &snapshot, shape);
        }
        if previous_shape != *shape && *shape == ProfileShape::Sketch {
            // The section modal decides: Finish makes this sketch stock,
            // Cancel leaves the preset untouched.
            *shape = previous_shape;
            *section_request = Some(SectionRequest::Fresh);
        }
        if previous_shape == ProfileShape::Sketch && *shape != ProfileShape::Sketch {
            *section = None;
        }
        if previous_shape != *shape {
            malformed.retain(|key, _| !key.starts_with("stock."));
            if *shape == ProfileShape::ItemLine8_40x40 {
                *width_mm = 40.;
                *height_mm = 40.;
                *wall_mm = None;
            }
            if *shape == ProfileShape::Round {
                *height_mm = *width_mm;
            }
            if *shape == ProfileShape::Angle && wall_mm.is_none() {
                *wall_mm = Some(2.);
            }
            if *shape != ProfileShape::Rectangular {
                *corner_radius_mm = None;
            }
            // A table size belongs to one shape; the new shape starts custom.
            *standard_size = None;
            if shape.has_web() {
                // Start from a section that validates: flanges and web of a
                // tenth of the smaller side.
                let t = (width_mm.min(*height_mm) / 10.).max(1.);
                wall_mm.get_or_insert(t);
                web_mm.get_or_insert(t);
            } else {
                *web_mm = None;
            }
        }
        if matches!(*shape, ProfileShape::Rectangular | ProfileShape::Round) && !solid_rectangular {
            let mut hollow = wall_mm.is_some();
            if ui
                .checkbox(&mut hollow, crate::localization::text("Hollow section"))
                .changed()
            {
                *wall_mm = if hollow { Some(2.) } else { None };
                malformed.remove(picker::WALL);
            }
        }
    }
    if !solid_rectangular && picker::size_picker(ui, spec) {
        malformed.retain(|key, _| !key.starts_with("stock."));
    }
    let current = spec.clone();
    let standard = picker::standard_row(&current);
    if let Some(text) = picker::description(&current) {
        ui.label(egui::RichText::new(text).strong());
    }
    let StockKind::Profile {
        designation,
        length_mm,
        width_mm,
        height_mm,
        wall_mm,
        shape,
        section,
        corner_radius_mm,
        web_mm,
        standard_size: _,
        saw_kerf_mm,
    } = spec
    else {
        return;
    };
    match *shape {
        ProfileShape::Sketch => {
            if let Some(section) = picker::section(&current) {
                picker::picture(ui, egui::vec2(120., 80.), &picker::art(&section));
            }
            ui.label(crate::localization::localized_format!(
                "Custom section · {width_mm} × {height_mm} mm · {} sketch elements",
                "Eigener Querschnitt · {width_mm} × {height_mm} mm · {} Skizzenelemente",
                section.as_ref().map_or(0, |s| s.sketch.curves.len())
            ));
            ui.small(crate::localization::text(
                "Width and height follow the section sketch.",
            ));
            if ui
                .button(crate::localization::text("Edit section sketch…"))
                .on_hover_text(crate::localization::text(
                    "Open the section's sketch elements and dimensions",
                ))
                .clicked()
            {
                *section_request = Some(SectionRequest::Edit);
            }
        }
        ProfileShape::ItemLine8_40x40 => {
            crate::modeling::diagram::show(
                ui,
                "profile-stock-diagram",
                &picker::diagram(&current),
                180.,
                Default::default(),
                &|key| picker::callout_value(&current, key),
            );
            ui.label(crate::localization::text(
                "40 × 40 mm · four open 8 mm grooves · Ø6.8 mm core",
            ));
            ui.label(crate::localization::text(
                "item 0.0.026.03 mounting dimensions with simplified groove flanks",
            ));
        }
        _ => {
            link.invalid = picker::invalid_key(&current);
            link.diagram(
                ui,
                "profile-stock-diagram",
                &picker::diagram(&current),
                200.,
                &|key| picker::callout_value(&current, key),
            );
            if let Some(row) = standard {
                ui.small(picker::standard_note(row));
                ui.small(crate::localization::text("Table sizes fix every dimension. Choose Custom size to edit them; custom sections have sharp corners."));
            }
            // A table size's dimensions are shown, linked, but not edited.
            let editable = standard.is_none();
            ui.add_enabled_ui(editable, |ui| {
                if *shape == ProfileShape::Round {
                    let previous_diameter = *width_mm;
                    picker::linked_number(
                        ui,
                        &mut link,
                        picker::DIAMETER,
                        "Outside diameter",
                        width_mm,
                        "Outside diameter of the round section",
                        malformed,
                    );
                    if previous_diameter != *width_mm {
                        *height_mm = *width_mm;
                    }
                } else {
                    picker::linked_number(
                        ui,
                        &mut link,
                        picker::WIDTH,
                        "Width",
                        width_mm,
                        "Section width across the bottom",
                        malformed,
                    );
                    picker::linked_number(
                        ui,
                        &mut link,
                        picker::HEIGHT,
                        "Height",
                        height_mm,
                        "Section height",
                        malformed,
                    );
                }
                if let Some(v) = wall_mm {
                    let (label, help) = match *shape {
                        ProfileShape::Angle => ("Leg thickness", "Thickness of both legs"),
                        _ if shape.has_web() => ("Flange thickness", "Thickness of the flanges"),
                        _ => ("Wall", "Tube wall thickness"),
                    };
                    picker::linked_number(ui, &mut link, picker::WALL, label, v, help, malformed);
                }
                if let Some(v) = web_mm.as_mut().filter(|_| shape.has_web()) {
                    picker::linked_number(
                        ui,
                        &mut link,
                        picker::WEB,
                        "Web thickness",
                        v,
                        "Thickness of the web between or below the flanges",
                        malformed,
                    );
                }
                if let Some(row) = standard {
                    let mut root = row.root_radius_mm;
                    picker::linked_number(
                        ui,
                        &mut link,
                        picker::ROOT,
                        "Root radius",
                        &mut root,
                        "Radius between web and flanges, from the standard table",
                        malformed,
                    );
                    if let Some(mut toe) = row.toe_radius_mm {
                        picker::linked_number(
                            ui,
                            &mut link,
                            picker::TOE,
                            "Toe radius",
                            &mut toe,
                            "Radius at the tapered flange tips, from the standard table",
                            malformed,
                        );
                    }
                }
            });
            if let Some(problem) = multicad_core::materials::web_problem(
                *shape, *width_mm, *height_mm, *wall_mm, *web_mm,
            ) {
                ui.colored_label(ui.visuals().error_fg_color, problem);
            }
            if *shape == ProfileShape::Rectangular && !solid_rectangular {
                let mut radius = corner_radius_mm.unwrap_or(0.);
                if picker::linked_number(
                    ui,
                    &mut link,
                    picker::RADIUS,
                    "Corner radius",
                    &mut radius,
                    "Outside corner radius; 0 for sharp corners. A tube's inside radius is this radius less the wall.",
                    malformed,
                ) {
                    *corner_radius_mm = (radius != 0.).then_some(radius);
                }
                let edited = StockKind::Profile {
                    designation: String::new(),
                    length_mm: *length_mm,
                    width_mm: *width_mm,
                    height_mm: *height_mm,
                    wall_mm: *wall_mm,
                    shape: *shape,
                    section: None,
                    corner_radius_mm: *corner_radius_mm,
                    web_mm: *web_mm,
                    standard_size: None,
                    saw_kerf_mm: None,
                };
                match corner_radius_mm.and_then(|r| {
                    multicad_core::materials::corner_radius_problem(
                        *shape, *width_mm, *height_mm, *wall_mm, r,
                    )
                }) {
                    Some(problem) => {
                        ui.colored_label(ui.visuals().error_fg_color, problem);
                    }
                    None => {
                        if let Some(note) = picker::inside_radius_note(&edited) {
                            ui.small(note);
                        }
                    }
                }
            }
        }
    }
    definition_text(ui, "Designation", designation, false).on_hover_text(
        crate::localization::text(
            "Your or your supplier's name for this stock, for example SHS 40×40×2",
        ),
    );
    if designation.trim().is_empty() || designation.len() > 256 {
        ui.colored_label(
            ui.visuals().error_fg_color,
            crate::localization::text("Enter a designation with 1–256 bytes"),
        );
    }
    number(
        ui,
        "Stock length",
        length_mm,
        "mm",
        |value| {
            positive(value).or((*shape == ProfileShape::ItemLine8_40x40 && value > 6000.)
                .then_some("Enter a stock length of at most 6000 mm"))
        },
        malformed,
    );
    ui.small(crate::localization::text("The bar length you buy, for the cut list. Each member's length comes from its drawn path or placement."));
    let mut kerf = saw_kerf_mm.unwrap_or(multicad_core::materials::DEFAULT_SAW_KERF_MM);
    let authored_kerf = saw_kerf_mm.is_some();
    number(
        ui,
        "Saw kerf",
        &mut kerf,
        "mm",
        |value| {
            nonnegative(value).or((authored_kerf && value >= *length_mm)
                .then_some("Enter a saw kerf smaller than the stock length"))
        },
        malformed,
    );
    if saw_kerf_mm.is_some() || kerf != multicad_core::materials::DEFAULT_SAW_KERF_MM {
        *saw_kerf_mm = Some(kerf);
    }
    ui.small(crate::localization::text(
        "The bar length each saw cut takes when cut lists nest members into bars.",
    ));
    picker::store_link(ui, link);
}

#[cfg(test)]
mod cad434_tests;
#[cfg(test)]
mod cad445_tests;
#[cfg(test)]
mod tests;

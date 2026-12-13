use super::{
    library::{Choice, Property, choice},
    tag_input::{self, Tags},
};
use eframe::egui::{self, Color32};
use multicad_core::{
    commands::{Actor, Channel, Request, Session, SessionStamp},
    document::{Document, EntityData, EntityId, Mutation},
    materials::*,
};
use std::collections::BTreeSet;

const PROPERTIES: [(Property, &str); 4] = [
    (Property::Material, "Manufacturing material"),
    (Property::Stock, "Stock"),
    (Property::Appearance, "Appearance override"),
    (Property::Hatch, "Section hatch override"),
];

impl Property {
    fn assignment(self, a: &mut Assignment) -> &mut Option<EntityId> {
        match self {
            Self::Material => &mut a.material,
            Self::Stock => &mut a.stock,
            Self::Appearance => &mut a.appearance,
            Self::Hatch => &mut a.hatch,
        }
    }

    fn reference(self, p: &mut PartProperties) -> &mut Option<LibraryRef> {
        match self {
            Self::Material => &mut p.material,
            Self::Stock => &mut p.stock,
            Self::Appearance => &mut p.appearance,
            Self::Hatch => &mut p.hatch,
        }
    }
}

struct Draft {
    document: EntityId,
    revision: u64,
    guard: SessionStamp,
    parts: Vec<EntityId>,
    choices: [Choice; PROPERTIES.len()],
    tags: Tags,
    original_tags: BTreeSet<String>,
    tag_mode: usize,
    original_mode: usize,
}
type DisplayKey = (EntityId, u64, crate::localization::Language, Vec<EntityId>);
struct DisplayCache {
    key: DisplayKey,
    lines: Vec<String>,
    diagnostics: BTreeSet<String>,
}
#[derive(Default)]
pub struct PartEditor {
    editing: Option<(EntityId, Vec<EntityId>)>,
    draft: Option<Draft>,
    error: Option<String>,
    cached: Option<DisplayCache>,
}
impl PartEditor {
    pub(crate) fn follows_selection(&mut self, s: &Session, selection: &[EntityId]) -> bool {
        let matches = self
            .editing
            .as_ref()
            .is_some_and(|(document, ids)| *document == s.document().id() && ids == selection);
        if !matches && !self.dirty() {
            self.stop_editing();
        }
        matches
    }
    pub(crate) fn start_editing(&mut self, s: &Session, selection: &[EntityId]) {
        self.editing = Some((s.document().id(), selection.to_vec()));
        self.load(s, &selected_parts(s.document(), selection));
    }
    pub(crate) fn stop_editing(&mut self) {
        self.editing = None;
        self.draft = None;
        self.error = None;
    }
    pub fn dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(|d| {
            !d.tags.text.trim().is_empty()
                || d.tags.values() != d.original_tags
                || d.tag_mode != d.original_mode
        })
    }
    fn load(&mut self, s: &Session, parts: &[EntityId]) {
        self.draft = None;
        self.error = None;
        let Some((part, others)) = parts.split_first() else {
            return;
        };
        let loaded = (|| {
            let read = |id| Assignment::from_part(s.document(), id).map_err(|e| e.to_string());
            let mut first = read(*part)?;
            let mut choices =
                PROPERTIES.map(|(field, _)| Choice::Value(*field.assignment(&mut first)));
            for &id in others {
                let mut other = read(id)?;
                for ((field, _), selected) in PROPERTIES.into_iter().zip(&mut choices) {
                    if *selected != Choice::Value(*field.assignment(&mut other)) {
                        *selected = Choice::Mixed;
                    }
                }
            }
            let original_tags = if parts.len() == 1 {
                match &s
                    .document()
                    .get(*part)
                    .ok_or("Selected Part is missing")?
                    .data
                {
                    EntityData::Part { tags, .. } => tags.clone(),
                    _ => BTreeSet::new(),
                }
            } else {
                BTreeSet::new()
            };
            let mode = if parts.len() == 1 { 2 } else { 0 };
            Ok::<_, String>(Draft {
                document: s.document().id(),
                revision: s.revision(),
                guard: s.stamp(),
                parts: parts.to_vec(),
                choices,
                tags: Tags::from_values(original_tags.clone()),
                original_tags,
                tag_mode: mode,
                original_mode: mode,
            })
        })();
        match loaded {
            Ok(draft) => self.draft = Some(draft),
            Err(error) => self.error = Some(error),
        }
    }
    fn current(&self, s: &Session, parts: &[EntityId]) -> Result<(), String> {
        let d = self.draft.as_ref().ok_or("Select a Part")?;
        if d.document != s.document().id()
            || d.revision != s.revision()
            || d.parts != parts
            || s.validate_stamp(&d.guard).is_err()
        {
            return Err("Source or selection changed. Discard tag edits before editing the current selection.".into());
        }
        Ok(())
    }
    fn apply_property(
        &mut self,
        s: &mut Session,
        parts: &[EntityId],
        index: usize,
        value: Option<EntityId>,
    ) -> Result<(), String> {
        self.current(s, parts)?;
        let d = self.draft.as_ref().expect("current draft");
        let (field, _) = PROPERTIES[index];
        let mut edits = Vec::new();
        for part in &d.parts {
            let mut assignment =
                Assignment::from_part(s.document(), *part).map_err(|e| e.to_string())?;
            let target = field.assignment(&mut assignment);
            if *target == value {
                continue;
            }
            *target = value;
            let candidate = prepare_assignment(
                s,
                d.revision,
                Actor::local(Channel::Ui),
                &[*part],
                &assignment,
            )
            .map_err(|e| e.to_string())?;
            edits.push(Mutation::Replace(
                candidate
                    .document()
                    .get(*part)
                    .expect("prepared Part")
                    .clone(),
            ));
            let (id, mut properties) = part_properties(candidate.document(), *part)
                .map_err(|e| e.to_string())?
                .ok_or("Prepared Part properties are missing")?;
            // Only the edited assignment acknowledges its library content.
            // Existing review diagnostics on other definitions stay visible.
            if let Some((_, mut old)) =
                part_properties(s.document(), *part).map_err(|e| e.to_string())?
            {
                *field.reference(&mut old) = field.reference(&mut properties).take();
                properties = old;
            }
            let entity = LibraryDefinition::PartProperties(properties)
                .entity(
                    id,
                    &candidate
                        .document()
                        .get(id)
                        .expect("prepared metadata")
                        .name,
                )
                .map_err(|e| e.to_string())?;
            edits.push(if s.document().get(id).is_some() {
                Mutation::Replace(entity)
            } else {
                Mutation::Insert(entity)
            });
        }
        let prepared = s
            .prepare(Request {
                expected_revision: d.revision,
                actor: Actor::local(Channel::Ui),
                label: "Assign part properties".into(),
                edits,
            })
            .map_err(|e| e.to_string())?;
        s.commit(prepared).map_err(|e| e.to_string())?;
        let next = s.stamp();
        let d = self.draft.as_mut().expect("current draft");
        d.revision = s.revision();
        d.guard = next;
        d.choices[index] = Choice::Value(value);
        Ok(())
    }
    fn apply_tags(&mut self, s: &mut Session, parts: &[EntityId]) -> Result<(), String> {
        self.current(s, parts)?;
        let d = self.draft.as_ref().expect("current draft");
        let values = d.tags.values();
        let edit = match d.tag_mode {
            0 => TagEdit::Add(values.clone()),
            1 => TagEdit::Remove(values.clone()),
            _ => TagEdit::Replace(values.clone()),
        };
        let prepared = prepare_tags(s, d.revision, Actor::local(Channel::Ui), &d.parts, &edit)
            .map_err(|e| e.to_string())?;
        s.commit(prepared).map_err(|e| e.to_string())?;
        let next = s.stamp();
        let d = self.draft.as_mut().expect("current draft");
        d.revision = s.revision();
        d.guard = next;
        let values = if d.tag_mode == 2 {
            values
        } else {
            BTreeSet::new()
        };
        d.tags = Tags::from_values(values.clone());
        d.original_tags = values;
        d.original_mode = d.tag_mode;
        Ok(())
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        s: &mut Session,
        selection: &[EntityId],
        enabled: bool,
    ) {
        let parts = selected_parts(s.document(), selection);
        let changed = self.current(s, &parts).is_err();
        if changed && !self.dirty() {
            self.load(s, &parts);
        }
        let Some(d) = self.draft.as_ref() else {
            return;
        };
        let stale = self.current(s, &parts).is_err();
        let names = d
            .parts
            .iter()
            .map(|id| {
                s.document()
                    .get(*id)
                    .map_or("Missing Part", |e| e.name.as_str())
            })
            .collect::<Vec<_>>()
            .join(", ");
        ui.separator();
        ui.strong(crate::localization::text("Manufacturing properties"));
        if stale {
            ui.colored_label(Color32::LIGHT_YELLOW,crate::localization::localized_format!("Tag draft for {names}. Source or selection changed; discard to load the current selection.", "Tag-Entwurf für {names}. Quelle oder Auswahl wurde geändert. Verwerfen Sie den Entwurf, um die aktuelle Auswahl zu laden."));
        }
        let mut edit = None;
        ui.add_enabled_ui(enabled && !stale, |ui| {
            ui.small(crate::localization::localized_format!(
                "{} selected part(s)", "{} ausgewählte Bauteile", d.parts.len()
            ));
            if d.parts.len() > 1 {
                ui.small(crate::localization::text(
                    "Each changed property applies immediately to all selected Parts; other assignments are kept.",
                ));
            }
            for (index, ((field, label), mut selected)) in PROPERTIES.into_iter().zip(d.choices).enumerate() {
                if choice(ui, label, &mut selected, s, field)
                    && let Choice::Value(value) = selected
                {
                    edit = Some((index, value));
                }
            }
        });
        if let Some((index, value)) = edit {
            self.error = self.apply_property(s, &parts, index, value).err();
        }
        ui.separator();
        let tags_label = ui.label(crate::localization::text("Part tags"));
        ui.small(crate::localization::text(
            "Separate tags with commas. Press Enter or use the checkmark to apply. Tags are case-sensitive.",
        ));
        if self
            .draft
            .as_ref()
            .is_some_and(|draft| draft.parts.len() > 1)
        {
            ui.add_enabled_ui(enabled && !stale, |ui| {
                let d = self.draft.as_mut().expect("loaded");
                let modes = ["Add tags", "Remove tags", "Replace tags"];
                egui::ComboBox::from_id_salt("tag-mode")
                    .selected_text(crate::localization::text(modes[d.tag_mode]))
                    .show_ui(ui, |ui| {
                        for (i, label) in modes.into_iter().enumerate() {
                            if ui
                                .selectable_value(
                                    &mut d.tag_mode,
                                    i,
                                    crate::localization::text(label),
                                )
                                .clicked()
                            {
                                ui.close();
                            }
                        }
                    });
            });
        }
        let dirty = self.dirty();
        let d = self.draft.as_mut().expect("loaded");
        let actions = tag_input::show(
            ui,
            &mut d.tags,
            tags_label.id,
            enabled && !stale,
            enabled && !stale && dirty,
            dirty || stale,
        );
        if actions.discard {
            self.load(s, &parts);
        } else if actions.apply && self.dirty() {
            self.error = self.apply_tags(s, &parts).err();
        }
        if let Some(error) = &self.error {
            ui.colored_label(Color32::LIGHT_RED, crate::localization::feedback(error));
        }
    }

    pub(crate) fn summary(
        &mut self,
        ui: &mut egui::Ui,
        s: &Session,
        selection: &[EntityId],
        editing: bool,
    ) {
        use crate::localization::{current, localized_format, text};
        let parts = selected_parts(s.document(), selection);
        if parts.is_empty() {
            return;
        }
        let key = (s.document().id(), s.revision(), current(), parts);
        if self.cached.as_ref().is_none_or(|cached| cached.key != key) {
            let doc = s.document();
            let resolver = Resolver::new(doc);
            let mut lines = Vec::new();
            let mut assignments: [BTreeSet<Option<EntityId>>; 4] = Default::default();
            let mut shared_tags: Option<BTreeSet<String>> = None;
            let mut stock_details = None;
            let mut hatch_details = BTreeSet::new();
            let mut diagnostics = BTreeSet::new();
            let parts = &key.3;
            for id in parts {
                let part = doc.get(*id).expect("selected Part");
                let effective = resolver
                    .as_ref()
                    .map_err(ToString::to_string)
                    .and_then(|resolver| resolver.resolve(*id).map_err(|error| error.to_string()));
                match (effective, Assignment::from_part(doc, *id)) {
                    (Ok(properties), Ok(assigned)) => {
                        for (values, id) in assignments.iter_mut().zip([
                            properties.material,
                            properties.stock.as_ref().map(|(id, _)| *id),
                            assigned.appearance,
                            assigned.hatch,
                        ]) {
                            values.insert(id);
                        }
                        if stock_details.is_none()
                            && let Some((_, stock)) = properties.stock
                        {
                            stock_details = Some(stock_summary(&stock.specification));
                        }
                        hatch_details.insert(properties.hatch.map(|hatch| {
                            let pattern = text(hatch.pattern.label());
                            let angle = hatch.angle_deg;
                            let spacing = hatch.spacing_mm;
                            localized_format!(
                                "Section hatch: {pattern}, {angle}°, {spacing} mm on paper",
                                "Schnittschraffur: {pattern}, {angle}°, {spacing} mm auf Papier"
                            )
                        }));
                        diagnostics.extend(properties.diagnostics.into_iter().map(|d| d.message));
                    }
                    (Err(error), _) => {
                        diagnostics.insert(error);
                    }
                    (_, Err(error)) => {
                        diagnostics.insert(error.to_string());
                    }
                }
                if let EntityData::Part { tags, .. } = &part.data {
                    if let Some(shared) = &mut shared_tags {
                        shared.retain(|tag| tags.contains(tag));
                    } else {
                        shared_tags = Some(tags.clone());
                    }
                }
            }
            for ((label, default), values) in [
                ("Manufacturing material", "None"),
                ("Stock", "None"),
                ("Appearance override", "Inherit / none"),
                ("Section hatch override", "Inherit / none"),
            ]
            .into_iter()
            .zip(&assignments)
            {
                let value = match values.len() {
                    0 => continue,
                    1 => values
                        .first()
                        .copied()
                        .flatten()
                        .and_then(|id| doc.get(id))
                        .map_or_else(|| text(default), |entity| entity.name.as_str()),
                    _ => text("Mixed"),
                };
                lines.push(format!("{}: {value}", text(label)));
                if label == "Stock"
                    && values.len() == 1
                    && let Some(details) = &stock_details
                {
                    lines.push(details.clone());
                }
            }
            if hatch_details.len() == 1
                && let Some(Some(details)) = hatch_details.pop_first()
            {
                lines.push(details);
            }
            if let Some(tags) = shared_tags
                && !tags.is_empty()
            {
                let label = if parts.len() > 1 {
                    "Shared tags"
                } else {
                    "Part tags"
                };
                lines.push(format!(
                    "{}: {}",
                    text(label),
                    tags.into_iter().collect::<Vec<_>>().join(", ")
                ));
            }
            self.cached = Some(DisplayCache {
                key,
                lines,
                diagnostics,
            });
        }
        if selection.len() > 1 {
            let names: Vec<_> = selection
                .iter()
                .filter_map(|&id| {
                    selected_part(s.document(), id)?;
                    s.document().get(id).map(|entity| entity.name.as_str())
                })
                .collect();
            if names.len() > 1 {
                ui.small(localized_format!(
                    "{} selected objects",
                    "{} ausgewählte Objekte",
                    names.len()
                ));
            }
            for name in names.iter().take(6) {
                ui.label(*name);
            }
            if names.len() > 6 {
                ui.small(localized_format!(
                    "… and {} more",
                    "… und {} weitere",
                    names.len() - 6
                ));
            }
        }
        let cached = self.cached.as_ref().expect("computed summary");
        if !editing {
            ui.separator();
            ui.strong(text("Manufacturing properties"));
            for line in &cached.lines {
                ui.label(line);
            }
        }
        for warning in &cached.diagnostics {
            ui.colored_label(
                Color32::LIGHT_YELLOW,
                crate::localization::feedback(warning),
            );
        }
    }
}
pub(super) fn selected_parts(doc: &Document, ids: &[EntityId]) -> Vec<EntityId> {
    ids.iter()
        .filter_map(|&id| selected_part(doc, id))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn selected_part(doc: &Document, id: EntityId) -> Option<EntityId> {
    match &doc.get(id)?.data {
        EntityData::Part { .. } => Some(id),
        EntityData::Instance { component, .. }
            if matches!(&doc.get(*component)?.data, EntityData::Part { .. }) =>
        {
            Some(*component)
        }
        _ => None,
    }
}

fn stock_summary(stock: &StockKind) -> String {
    use crate::localization::{localized_format, text};
    match stock {
        StockKind::Panel {
            thickness_mm,
            length_mm,
            width_mm,
            grain,
        } => {
            let kind = text("Panel");
            let label = text("Grain");
            let grain = text(match grain {
                Grain::None => "None",
                Grain::AlongLength => "Along length",
                Grain::AcrossLength => "Across length",
            });
            format!("{kind} · {thickness_mm} mm · {length_mm} × {width_mm} mm · {label} {grain}")
        }
        StockKind::Sheet {
            thickness_mm,
            length_mm,
            width_mm,
            inside_bend_radius_mm,
            k_factor,
        } => localized_format!(
            "Sheet · {thickness_mm} mm · {length_mm} × {width_mm} mm · bend R{inside_bend_radius_mm} mm · K {k_factor}",
            "Blech · {thickness_mm} mm · {length_mm} × {width_mm} mm · Biegeradius {inside_bend_radius_mm} mm · K {k_factor}"
        ),
        StockKind::Profile {
            designation,
            length_mm,
            width_mm,
            height_mm,
            wall_mm,
            ..
        } => localized_format!(
            "{designation} · {length_mm} mm long · {width_mm} × {height_mm} mm{}",
            "{designation} · Länge {length_mm} mm · {width_mm} × {height_mm} mm{}",
            wall_mm.map_or(String::new(), |v| localized_format!(
                " · wall {v} mm",
                " · Wandstärke {v} mm"
            ))
        ),
        StockKind::Print {
            process,
            nozzle_mm,
            layer_height_mm,
        } => localized_format!(
            "{process} · layer {layer_height_mm} mm{}",
            "{process} · Schicht {layer_height_mm} mm{}",
            nozzle_mm.map_or(String::new(), |v| localized_format!(
                " · nozzle {v} mm",
                " · Düse {v} mm"
            ))
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{document::Entity, project_file::ContentHash};
    use std::collections::BTreeMap;
    struct Harness {
        ctx: egui::Context,
        editor: PartEditor,
        session: Session,
        selection: Vec<EntityId>,
        width: f32,
        shapes: Vec<egui::epaint::ClippedShape>,
        bounds: BTreeMap<String, egui::Rect>,
    }
    fn fixture() -> (Harness, Vec<EntityId>) {
        let mut document = Document::new("Part Inspector").unwrap();
        let mut ids = vec![];
        for name in ["Side", "Shelf"] {
            let part = Entity::new(
                name,
                EntityData::Part {
                    features: vec![],
                    material: None,
                    tags: BTreeSet::new(),
                },
            );
            ids.push(part.id);
            document.insert(part).unwrap();
        }
        let mut library = vec![];
        for name in ["Birch", "Steel"] {
            let material = Entity::new(
                name,
                EntityData::Material {
                    density_kg_m3: Some(650.),
                    color_rgba: [150, 170, 190, 255],
                    section_hatch: None,
                },
            );
            library.push(material.id);
            document.insert(material).unwrap();
        }
        for (name, definition) in [
            (
                "Panel stock",
                LibraryDefinition::Stock(Stock {
                    material: library[0],
                    paneling: None,
                    specification: StockKind::Panel {
                        thickness_mm: 18.,
                        length_mm: 2440.,
                        width_mm: 1220.,
                        grain: Grain::AlongLength,
                    },
                }),
            ),
            (
                "Blue appearance",
                LibraryDefinition::Appearance(Appearance::default()),
            ),
            (
                "Fine hatch",
                LibraryDefinition::Hatch(HatchStyle::default()),
            ),
        ] {
            let id = EntityId::new();
            document
                .insert(definition.entity(id, name).unwrap())
                .unwrap();
            library.push(id);
        }
        let mut h = Harness {
            ctx: egui::Context::default(),
            editor: PartEditor::default(),
            session: Session::new(document).unwrap(),
            selection: ids,
            width: 250.,
            shapes: vec![],
            bounds: BTreeMap::new(),
        };
        h.frame(vec![]);
        h.frame(vec![]);
        (h, library)
    }
    impl Harness {
        fn frame(&mut self, events: Vec<egui::Event>) {
            self.ctx.enable_accesskit();
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(self.width, 900.),
                    )),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    self.editor
                        .show(ui, &mut self.session, &self.selection, true)
                },
            );
            output.textures_delta.clear();
            if let Some(update) = &output.platform_output.accesskit_update {
                for (_, node) in &update.nodes {
                    if let (Some(label), Some(b)) = (node.label(), node.bounds()) {
                        self.bounds.insert(
                            label.into(),
                            egui::Rect::from_min_max(
                                egui::pos2(b.x0 as f32, b.y0 as f32),
                                egui::pos2(b.x1 as f32, b.y1 as f32),
                            ),
                        );
                    }
                }
            }
            self.shapes = output.shapes;
        }
        fn text_point(&self, label: &str) -> egui::Pos2 {
            fn find(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
                match shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, label)),
                    _ => None,
                }
            }
            // The open popup paints over fields that can show the same text.
            self.shapes
                .iter()
                .rev()
                .find_map(|s| find(&s.shape, label))
                .unwrap_or_else(|| panic!("Missing text {label}; {:?}", self.editor.error))
        }
        fn click(&mut self, point: egui::Pos2) {
            for pressed in [true, false] {
                self.frame(vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
            self.frame(vec![]);
        }
        fn button(&mut self, label: &str) {
            let point = self
                .bounds
                .get(label)
                .unwrap_or_else(|| panic!("Missing button {label}"))
                .center();
            self.click(point);
        }
        fn enter(&mut self, text: &str) {
            self.frame(vec![egui::Event::Text(text.into())]);
            self.frame(vec![]);
        }
        fn confirm_text(&mut self, text: &str) {
            let key = |pressed| egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![egui::Event::Text(text.into()), key(true)]);
            self.frame(vec![key(false)]);
            self.frame(vec![]);
        }
        fn input(&mut self) {
            let point = self.text_point("Add a tag…");
            self.click(point);
        }
        fn choose(&mut self, label: &str, option: &str) {
            let point = self.text_point(label) + egui::vec2(0., 23.);
            self.click(point);
            let point = self.text_point(option);
            self.click(point);
            self.click(egui::pos2(245., 3.));
        }
        fn mode(&mut self, mode: &str) {
            let current = ["Add tags", "Remove tags", "Replace tags"]
                [self.editor.draft.as_ref().unwrap().tag_mode];
            let point = self.text_point(current);
            self.click(point);
            let point = self.text_point(mode);
            self.click(point);
        }
        fn tags(&self, id: EntityId) -> BTreeSet<String> {
            match &self.session.document().get(id).unwrap().data {
                EntityData::Part { tags, .. } => tags.clone(),
                _ => panic!(),
            }
        }
    }
    #[test]
    fn focused_enter_applies_tail_and_direct_chip_changes_in_one_revision() {
        let (mut h, _) = fixture();
        h.selection.truncate(1);
        h.frame(vec![]);
        let part = h.selection[0];
        h.input();
        h.confirm_text("Hallo");
        assert_eq!(h.session.revision(), 1);
        assert_eq!(h.tags(part), BTreeSet::from(["Hallo".into()]));
        assert!(!h.shapes.iter().any(|shape|
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Replace tags")
        ));

        for width in [250., 164.] {
            h.width = width;
            h.frame(vec![]);
            h.frame(vec![]);
            let chip = h.text_point("Hallo");
            let field = h.text_point("Add a tag…");
            assert!(
                (chip.y - field.y).abs() <= 2. && chip.x < field.x,
                "{width}: {chip:?} {field:?}"
            );
        }

        let long = "Übergröße".repeat(10);
        h.input();
        h.confirm_text(&format!("keep,old,remove,{long}"));
        assert_eq!(h.session.revision(), 2);
        let before = h.tags(part);
        assert_eq!(before.len(), 5);
        assert!(h.bounds[&format!("Remove tag {long}")].right() <= h.width);
        assert!(h.bounds["Apply tags"].right() <= h.width);
        assert!(h.bounds["Discard tag edits"].right() <= h.width);

        h.button("Remove tag old");
        h.button("Remove tag remove");
        h.input();
        h.enter("new,");
        assert_eq!(h.tags(part), before, "comma only stages a chip");
        h.confirm_text("tail");
        assert_eq!(h.session.revision(), 3);
        assert_eq!(
            h.tags(part),
            BTreeSet::from([
                "Hallo".into(),
                "keep".into(),
                "new".into(),
                "tail".into(),
                long
            ])
        );
        h.confirm_text("");
        assert_eq!(h.session.revision(), 3);
        h.session.undo(3, Actor::local(Channel::Ui)).unwrap();
        assert_eq!(h.tags(part), before);
    }

    #[test]
    fn comma_paste_tokens_continued_typing_dedup_removal_and_inline_actions() {
        let (mut h, _) = fixture();
        h.selection.truncate(1);
        h.frame(vec![]);
        let part = h.selection[0];
        let before = h.session.document().clone();
        h.input();
        h.enter("cabinet,");
        assert_eq!(
            h.editor.draft.as_ref().unwrap().tags.tokens,
            vec!["cabinet"]
        );
        assert!(h.editor.draft.as_ref().unwrap().tags.text.is_empty());
        h.enter("cn");
        h.enter("c,");
        assert_eq!(
            h.editor.draft.as_ref().unwrap().tags.tokens,
            vec!["cabinet", "cnc"]
        );
        h.frame(vec![egui::Event::Paste("cnc, CNC, export".into())]);
        h.frame(vec![]);
        assert_eq!(
            h.editor.draft.as_ref().unwrap().tags.tokens,
            vec!["cabinet", "cnc", "CNC"]
        );
        assert_eq!(h.editor.draft.as_ref().unwrap().tags.text, " export");
        assert_eq!(h.session.document(), &before);
        h.button("Remove tag cnc");
        assert!(
            !h.editor
                .draft
                .as_ref()
                .unwrap()
                .tags
                .tokens
                .contains(&"cnc".into())
        );
        h.button("Apply tags");
        assert_eq!(
            h.tags(part),
            BTreeSet::from(["cabinet".into(), "CNC".into(), "export".into()])
        );
        assert!(!h.editor.dirty());
        h.input();
        h.enter("discard-me,");
        h.button("Discard tag edits");
        assert!(!h.tags(part).contains("discard-me"));
        assert!(!h.editor.dirty());
        for tag in ["cabinet", "CNC", "export"] {
            h.button(&format!("Remove tag {tag}"));
        }
        h.button("Apply tags");
        assert!(h.tags(part).is_empty());
        h.session
            .undo(h.session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(h.tags(part).len(), 3);
    }
    #[test]
    fn mixed_property_popups_apply_one_choice_to_all_parts_and_undo_together() {
        let (mut h, library) = fixture();
        h.selection.sort_unstable();
        let initial = [
            Assignment {
                material: Some(library[0]),
                stock: None,
                appearance: Some(library[3]),
                hatch: Some(library[4]),
            },
            Assignment {
                material: Some(library[1]),
                stock: None,
                appearance: None,
                hatch: None,
            },
        ];
        for (&part, assignment) in h.selection.iter().zip(&initial) {
            let prepared = prepare_assignment(
                &h.session,
                h.session.revision(),
                Actor::local(Channel::Ui),
                &[part],
                assignment,
            )
            .unwrap();
            h.session.commit(prepared).unwrap();
        }
        let before = h.session.document().clone();
        for (label, option, field, value) in [
            (
                "Manufacturing material",
                "Birch",
                Property::Material,
                Some(library[0]),
            ),
            (
                "Manufacturing material",
                "Steel",
                Property::Material,
                Some(library[1]),
            ),
            (
                "Manufacturing material",
                "Inherit / none",
                Property::Material,
                None,
            ),
            (
                "Appearance override",
                "Blue appearance",
                Property::Appearance,
                Some(library[3]),
            ),
            (
                "Section hatch override",
                "Fine hatch",
                Property::Hatch,
                Some(library[4]),
            ),
        ] {
            h.frame(vec![]);
            h.frame(vec![]);
            h.text_point("Mixed");
            let revision = h.session.revision();
            h.choose(label, option);
            assert_eq!(
                h.session.revision(),
                revision + 1,
                "{label}: {option} {:?}",
                h.editor.error
            );
            for (&part, mut expected) in h.selection.iter().zip(initial.clone()) {
                *field.assignment(&mut expected) = value;
                assert_eq!(
                    Assignment::from_part(h.session.document(), part).unwrap(),
                    expected,
                    "{label}: {option}",
                );
            }
            h.session
                .undo(revision + 1, Actor::local(Channel::Ui))
                .unwrap();
            assert_eq!(h.session.document(), &before);
        }

        // Panel stock belongs to Birch. Reject a mixed-material assignment
        // without changing even the compatible part.
        h.frame(vec![]);
        h.choose("Stock", "Panel stock");
        assert!(
            h.editor
                .error
                .as_deref()
                .unwrap()
                .contains("different manufacturing material")
        );
        assert_eq!(h.session.document(), &before);

        h.choose("Manufacturing material", "Birch");
        let part = h.selection[0];
        let mut first = Assignment::from_part(h.session.document(), part).unwrap();
        first.stock = Some(library[2]);
        let prepared = prepare_assignment(
            &h.session,
            h.session.revision(),
            Actor::local(Channel::Ui),
            &[part],
            &first,
        )
        .unwrap();
        h.session.commit(prepared).unwrap();
        h.frame(vec![]);
        let before = h.session.document().clone();
        let revision = h.session.revision();
        h.choose("Stock", "Panel stock");
        for &part in &h.selection {
            assert_eq!(
                Assignment::from_part(h.session.document(), part)
                    .unwrap()
                    .stock,
                first.stock
            );
        }
        h.session
            .undo(revision + 1, Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(h.session.document(), &before);
    }

    #[test]
    fn immediate_property_dropdowns_preserve_pending_tags_and_other_mixed_assignments() {
        let (mut h, library) = fixture();
        let second = h.selection[1];
        let mut assignment = Assignment::from_part(h.session.document(), second).unwrap();
        assignment.material = Some(library[1]);
        h.session
            .commit(
                prepare_assignment(
                    &h.session,
                    0,
                    Actor::local(Channel::Ui),
                    &[second],
                    &assignment,
                )
                .unwrap(),
            )
            .unwrap();
        h.frame(vec![]);
        h.input();
        h.enter("maker,");
        let before = h.session.document().clone();
        h.choose("Appearance override", "Blue appearance");
        assert_eq!(h.session.revision(), 2);
        assert!(h.editor.dirty());
        assert_eq!(h.editor.draft.as_ref().unwrap().revision, 2);
        assert_eq!(h.tags(second), BTreeSet::new());
        assert_eq!(
            Assignment::from_part(h.session.document(), second)
                .unwrap()
                .material,
            Some(library[1])
        );
        for id in &h.selection {
            assert_eq!(
                Assignment::from_part(h.session.document(), *id)
                    .unwrap()
                    .appearance,
                Some(library[3])
            );
        }
        h.button("Apply tags");
        assert!(h.tags(second).contains("maker"));
        h.session
            .undo(h.session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        h.session
            .undo(h.session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(h.session.document(), &before);
        h.frame(vec![]);
        h.choose("Manufacturing material", "Birch");
        assert!(h.selection.iter().all(|id| {
            Assignment::from_part(h.session.document(), *id)
                .unwrap()
                .material
                == Some(library[0])
        }));
        h.choose("Stock", "Panel stock");
        assert!(h.selection.iter().all(|id| {
            Assignment::from_part(h.session.document(), *id)
                .unwrap()
                .stock
                == Some(library[2])
        }));
        h.choose("Section hatch override", "Fine hatch");
        assert!(h.selection.iter().all(|id| {
            Assignment::from_part(h.session.document(), *id)
                .unwrap()
                .hatch
                == Some(library[4])
        }));
    }
    #[test]
    fn multiselect_add_remove_replace_empty_modes_are_atomic_and_undoable() {
        let (mut h, _) = fixture();
        let ids = h.selection.clone();
        h.input();
        h.enter("cnc,CNC,cnc,");
        h.button("Apply tags");
        for id in &ids {
            assert_eq!(h.tags(*id), BTreeSet::from(["cnc".into(), "CNC".into()]));
        }
        h.mode("Remove tags");
        h.input();
        h.enter("cnc,");
        h.button("Apply tags");
        for id in &ids {
            assert_eq!(h.tags(*id), BTreeSet::from(["CNC".into()]));
        }
        h.mode("Replace tags");
        h.button("Apply tags");
        assert!(ids.iter().all(|id| h.tags(*id).is_empty()));
        h.session
            .undo(h.session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        assert!(
            ids.iter()
                .all(|id| h.tags(*id) == BTreeSet::from(["CNC".into()]))
        );
    }
    #[test]
    fn stale_selection_revision_and_foreign_session_never_receive_pending_tags() {
        let (mut h, _) = fixture();
        let parts = h.selection.clone();
        h.selection = vec![parts[0]];
        h.frame(vec![]);
        h.input();
        h.enter("first-only,");
        let before = h.session.document().clone();
        h.selection = vec![parts[1]];
        h.frame(vec![]);
        h.button("Apply tags");
        assert_eq!(h.session.document(), &before);
        assert_eq!(h.editor.draft.as_ref().unwrap().parts, vec![parts[0]]);
        h.button("Discard tag edits");
        assert_eq!(h.editor.draft.as_ref().unwrap().parts, vec![parts[1]]);
        h.input();
        h.enter("second-only,");
        h.button("Apply tags");
        assert!(h.tags(parts[0]).is_empty());
        assert!(h.tags(parts[1]).contains("second-only"));
        h.input();
        h.enter("stale,");
        h.session
            .undo(h.session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        h.frame(vec![]);
        h.button("Apply tags");
        assert!(h.tags(parts[1]).is_empty());
        let source = ContentHash::document(h.session.document()).unwrap();
        let mut foreign = Session::new(h.session.document().clone()).unwrap();
        assert!(h.editor.apply_tags(&mut foreign, &h.selection).is_err());
        assert_eq!(ContentHash::document(foreign.document()).unwrap(), source);
        h.button("Discard tag edits");
        assert!(!h.editor.dirty());
    }
    #[test]
    fn inline_actions_stay_inside_the_outlined_tag_field() {
        let (mut h, _) = fixture();
        h.input();
        h.enter("long-label-one,second,third,");
        let apply = h.bounds["Apply tags"];
        let cancel = h.bounds["Discard tag edits"];
        let outline = h
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(r) if r.stroke.color == Color32::from_rgb(78, 98, 122) => {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("outlined field");
        assert!(outline.contains_rect(apply));
        assert!(outline.contains_rect(cancel));
        assert!(apply.right() <= cancel.left());
        assert!(!h.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t)if t.galley.text()=="Apply part properties")));
    }
    #[test]
    fn changing_appearance_does_not_acknowledge_unedited_stock_content() {
        let (mut h, library) = fixture();
        h.selection.truncate(1);
        h.frame(vec![]);
        let part = h.selection[0];
        h.choose("Manufacturing material", "Birch");
        h.choose("Stock", "Panel stock");
        let before = part_properties(h.session.document(), part)
            .unwrap()
            .unwrap()
            .1
            .stock
            .unwrap();
        let mut stock = match read(h.session.document().get(library[2]).unwrap())
            .unwrap()
            .unwrap()
        {
            LibraryDefinition::Stock(stock) => stock,
            _ => panic!(),
        };
        if let StockKind::Panel { thickness_mm, .. } = &mut stock.specification {
            *thickness_mm = 19.;
        }
        let entity = LibraryDefinition::Stock(stock)
            .entity(library[2], "Panel stock")
            .unwrap();
        h.session
            .commit(
                prepare_library(
                    &h.session,
                    h.session.revision(),
                    Actor::local(Channel::Ui),
                    &[entity],
                )
                .unwrap(),
            )
            .unwrap();
        h.frame(vec![]);
        h.choose("Appearance override", "Blue appearance");
        let properties = part_properties(h.session.document(), part)
            .unwrap()
            .unwrap()
            .1;
        assert_eq!(properties.stock, Some(before));
        assert!(
            resolve(h.session.document(), part)
                .unwrap()
                .diagnostics
                .iter()
                .any(|d| d.kind == DiagnosticKind::DefinitionChanged)
        );
    }
    #[test]
    fn same_document_and_revision_in_a_new_session_cannot_receive_old_draft() {
        let (mut h, _) = fixture();
        h.selection.truncate(1);
        h.frame(vec![]);
        h.input();
        h.enter("pending,");
        let source = h.session.document().clone();
        let mut other = Session::new(source.clone()).unwrap();
        assert_eq!(other.revision(), h.session.revision());
        assert_eq!(other.document().id(), h.session.document().id());
        assert!(h.editor.apply_tags(&mut other, &h.selection).is_err());
        assert_eq!(other.document(), &source);
        assert!(h.editor.dirty());
    }
    #[test]
    fn invalid_tag_keeps_source_unchanged_and_can_be_removed_and_repaired() {
        let (mut h, _) = fixture();
        h.selection.truncate(1);
        h.frame(vec![]);
        let source = h.session.document().clone();
        h.input();
        let long = "x".repeat(129);
        h.enter(&format!("{long},"));
        h.button("Apply tags");
        assert_eq!(h.session.document(), &source);
        assert!(h.editor.error.as_deref().unwrap().contains("1–128"));
        h.button(&format!("Remove tag {long}"));
        h.input();
        h.enter("valid,");
        h.button("Apply tags");
        assert_eq!(h.tags(h.selection[0]), BTreeSet::from(["valid".into()]));
        assert!(h.editor.error.is_none());
    }
}
